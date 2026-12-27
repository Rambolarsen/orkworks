/** Fixed desktop-main transport for stored provider authority and reviewed Peon/Taskmaster grant approval. */
import { sidecarUrl, type SidecarFetchImpl } from "./sidecarClient.ts";

export type PrivacyRevision = number[];
export type ExecutionLocation = "local" | "external" | "unknown";
export interface PrivacyGrantView {
  verifiedCodexVersion?: string;
  verifiedClaudeVersion?: string;
  grantRevision: PrivacyRevision;
  workspace: string;
  purpose: "peon" | "taskmaster_manual" | "taskmaster_background";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: ExecutionLocation;
  context: "peon_terminal" | "session_observations" | "workflow" | "source_code";
  exclusions: string[];
  disclosureVersion: number;
}
export type PrivacyAuthorityView = { dispatchIntegration: "active" } & (
  { state: "stored"; revision: PrivacyRevision | null; locallyDenied: boolean; grants: PrivacyGrantView[] }
  | { state: "recovery-required"; pendingId: string }
  | { state: "corrupt"; recoveryToken: number[] }
);
export type PrivacyAuthorityMutation =
  | { action: "approvePeon"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "approveTaskmasterManual"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "approveTaskmasterBackground"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "revokeGrant"; expectedRevision: PrivacyRevision | null; grantRevision: PrivacyRevision }
  | { action: "revokeAll"; expectedRevision: PrivacyRevision | null }
  | { action: "recoverPending"; pendingId: string }
  | { action: "recoverCorrupt"; recoveryToken: number[] };

export type TaskmasterReviewPurpose = "taskmaster_manual" | "taskmaster_background";

export interface TaskmasterOllamaContextLimits {
  maxWorkflowObservations: number;
  maxProposedRecommendations: number;
  includesRollupSnapshots: true;
  maxRollupInputBytes: number;
  repositoryFilesEnabled: boolean;
  maxFiles: number;
  maxSingleFileBytes: number;
  maxRangeBytes: number;
  maxRanges: number;
  maxTotalBytes: number;
  maxDepth: number;
  maxPaths: number;
  maxCatalogPaths: number;
  maxCatalogBytes: number;
}

export interface TaskmasterCliContextLimits {
  mode: "cli_read_only";
  reasoningEffort: string | null;
  maxWorkflowObservations: number;
  maxObservationDescriptionChars: number;
  maxObservationEvidenceChars: number;
  embeddedBrainPageBudgetBytes: number;
  maxBackgroundRunsPerDay: number;
  backgroundCooldownMinutes: number;
  cliDirectReadOnlyRepositoryInspection: true;
  sidecarFileCapsEnforced: false;
}

export type TaskmasterContextLimits = TaskmasterOllamaContextLimits | TaskmasterCliContextLimits;

export interface TaskmasterPurposeDisclosure {
  purpose: TaskmasterReviewPurpose;
  automatic: boolean;
  provider: string;
  model: string;
  endpoint: string | null;
  execution: ExecutionLocation;
  context: "session_observations" | "workflow" | "source_code";
  exclusions: string[];
  disclosureVersion: number;
  includesSignedReferenceKnowledge: true;
  existingWorkflowApprovalGatesRetained: true;
  contextLimits: TaskmasterContextLimits;
}

export interface TaskmasterDisclosurePreview {
  manualCodexPolicy?: UpdatePolicy;
  manualClaudePolicy?: UpdatePolicy;
  backgroundCodexPolicy?: UpdatePolicy;
  backgroundClaudePolicy?: UpdatePolicy;
  manualAuthorization?: AuthorizationStatus;
  backgroundAuthorization?: AuthorizationStatus;
  state: "preview-only";
  dispatchIntegration: "active";
  workspace: string;
  manual: TaskmasterPurposeDisclosure | null;
  background: TaskmasterPurposeDisclosure | null;
}

export interface TaskmasterDisclosureReview extends TaskmasterPurposeDisclosure {
  verifiedCodexVersion?: string;
  verifiedClaudeVersion?: string;
  canTrustCodexUpdates?: true;
  canTrustClaudeUpdates?: true;
  state: "review-ready";
  dispatchIntegration: "active";
  workspace: string;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

export interface PeonDisclosureContextLimits {
  outputPrefixMaxScalars: number;
  titleInstructionPrefixMaxScalars: number;
  titleRecentOutputSuffixMaxScalars: number;
  derivedPrReferenceMaxCount: number;
  derivedPrReferenceMaxDigits: number;
  derivedPrReferenceSource: {
    outputAndFinalScan: "full-available-terminal-output";
    title: "full-user-instruction";
  };
  titleIncludesContextualRefinementFlag: true;
}

export type UpdateRequest = boolean | "claude-code";
export type UpdatePolicy = "verified" | "exact";
export type AuthorizationStatus = "authorized" | "missing" | "changed" | "unavailable" | "verification_failed";

export interface PeonDisclosurePreview {
  authorization?: AuthorizationStatus;
  codexPolicy?: UpdatePolicy;
  claudePolicy?: UpdatePolicy;
  state: "preview-only";
  dispatchIntegration: "active";
  workspace: string;
  purpose: "peon";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: ExecutionLocation;
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
}

export interface PeonDisclosureReview {
  verifiedCodexVersion?: string;
  verifiedClaudeVersion?: string;
  canTrustCodexUpdates?: true;
  canTrustClaudeUpdates?: true;
  state: "review-ready";
  dispatchIntegration: "active";
  workspace: string;
  purpose: "peon";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: ExecutionLocation;
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

interface PrivacyContext {
  port: number;
  token: string;
  signal: AbortSignal;
  assertCurrent(): void;
}
interface PrivacyAuthorityIpcDependencies {
  handle(name: string, handler: (event: unknown, ...args: unknown[]) => Promise<unknown>): void;
  withReady<T>(operation: (context: PrivacyContext) => Promise<T>): Promise<T>;
  enqueueSettingsWrite<T>(operation: () => Promise<T>): Promise<T>;
  assertPeonSettingsRestored(): void;
  pendingPeonRestore(): Promise<void> | undefined;
  duringPeonAuthorityChange?<T>(operation: () => Promise<T>): Promise<T>;
  fetcher?: SidecarFetchImpl;
}
const MAX_RESPONSE = 2 * 1024 * 1024;
const record = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
const exactKeys = (value: Record<string, unknown>, keys: string[]) => Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
const bytes = (value: unknown, length: number): value is number[] => Array.isArray(value) && value.length === length && Array.from(value).every(item => Number.isInteger(item) && item >= 0 && item <= 255);
const revision = (value: unknown): value is PrivacyRevision => bytes(value, 16) && (value[6] & 0xf0) === 0x40 && (value[8] & 0xc0) === 0x80;
const expectedRevision = (value: unknown): value is PrivacyRevision | null => value === null || revision(value);
const pendingId = (value: unknown): value is string => typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value);
const text = (value: unknown, limit: number): value is string => typeof value === "string" && value.length > 0 && Buffer.byteLength(value) <= limit && !/[\x00-\x1f\x7f-\x9f]/u.test(value);
const oneOf = <T extends string>(value: unknown, options: readonly T[]): value is T => typeof value === "string" && options.includes(value as T);

function parseApproveMutation(raw: Record<string, unknown>): PrivacyAuthorityMutation | null {
  if (
    (raw.action === "approvePeon" || raw.action === "approveTaskmasterManual" || raw.action === "approveTaskmasterBackground")
    && exactKeys(raw, ["action", "expectedRevision", "reviewToken"])
    && expectedRevision(raw.expectedRevision)
    && bytes(raw.reviewToken, 32)
  ) {
    return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision], reviewToken: [...raw.reviewToken] };
  }
  return null;
}

function mutation(raw: unknown): PrivacyAuthorityMutation {
  if (!record(raw)) throw new Error("Invalid privacy authority request");
  const approval = parseApproveMutation(raw);
  if (approval) return approval;
  if (raw.action === "revokeAll" && exactKeys(raw, ["action", "expectedRevision"]) && expectedRevision(raw.expectedRevision)) {
    return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision] };
  }
  if (raw.action === "revokeGrant" && exactKeys(raw, ["action", "expectedRevision", "grantRevision"]) && expectedRevision(raw.expectedRevision) && revision(raw.grantRevision)) {
    return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision], grantRevision: [...raw.grantRevision] };
  }
  if (raw.action === "recoverPending" && exactKeys(raw, ["action", "pendingId"]) && pendingId(raw.pendingId)) {
    return { action: raw.action, pendingId: raw.pendingId };
  }
  if (raw.action === "recoverCorrupt" && exactKeys(raw, ["action", "recoveryToken"]) && bytes(raw.recoveryToken, 32)) {
    return { action: raw.action, recoveryToken: [...raw.recoveryToken] };
  }
  throw new Error("Invalid privacy authority request");
}

function invalidResponse(label = "Invalid privacy authority response"): never { throw new Error(label); }
const positiveInt = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffffffff;
const nonNegativeInt = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffffffff;
function canonicalOrigin(value: unknown): value is string {
  return typeof value === "string" && endpoint(value) && !value.endsWith("/") && !value.includes("?") && !value.includes("#");
}
function endpoint(value: unknown): value is string | null {
  if (value === null) return true;
  if (!text(value, 2048)) return false;
  try {
    const url = new URL(value);
    return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && url.pathname === "/" && !url.search && !url.hash;
  } catch { return false; }
}
function reviewPolicy(raw: Record<string, unknown>, requested?: UpdateRequest) {
  const claude = raw.provider === "claude-code";
  const version = claude ? raw.verifiedClaudeVersion : raw.verifiedCodexVersion;
  const offered = claude ? raw.canTrustClaudeUpdates : raw.canTrustCodexUpdates;
  if (claude ? raw.verifiedCodexVersion !== undefined || raw.canTrustCodexUpdates !== undefined
    : raw.verifiedClaudeVersion !== undefined || raw.canTrustClaudeUpdates !== undefined) invalidResponse();
  if (requested !== undefined && (Boolean(requested) !== (version !== undefined)
    || (requested && claude !== (requested === "claude-code")))) invalidResponse();
  if (version === undefined && offered === undefined) return {};
  if ((!claude && raw.provider !== "codex") || raw.endpoint !== null || raw.execution !== "unknown") invalidResponse();
  if (offered !== undefined) {
    if (requested !== false || offered !== true || version !== undefined) invalidResponse();
    return claude ? { canTrustClaudeUpdates: true as const } : { canTrustCodexUpdates: true as const };
  }
  if (raw.disclosureVersion !== (raw.purpose === "peon" ? 2 : 3)
    || typeof version !== "string" || version.length > 32 || version.split(".").length !== 3
    || version.split(".").some(part => !/^(0|[1-9][0-9]*)$/.test(part) || Number(part) > 0xffffffff)) invalidResponse();
  return claude ? { verifiedClaudeVersion: version } : { verifiedCodexVersion: version };
}

function grant(raw: unknown): PrivacyGrantView {
  if (!record(raw) || !revision(raw.grantRevision) || !text(raw.workspace, 4096)
    || !oneOf(raw.purpose, ["peon", "taskmaster_manual", "taskmaster_background"] as const)
    || !text(raw.provider, 256) || !text(raw.model, 512) || !endpoint(raw.endpoint)
    || !oneOf(raw.execution, ["local", "external", "unknown"] as const)
    || !oneOf(raw.context, ["peon_terminal", "session_observations", "workflow", "source_code"] as const)
    || !Array.isArray(raw.exclusions) || raw.exclusions.length > 64 || !raw.exclusions.every(value => text(value, 512))
    || typeof raw.disclosureVersion !== "number" || !Number.isInteger(raw.disclosureVersion) || raw.disclosureVersion < 1 || raw.disclosureVersion > 0xffffffff) invalidResponse();
  if ((raw.provider === "ollama" && raw.endpoint === null)
    || (raw.purpose === "peon" ? raw.context !== "peon_terminal" || raw.exclusions.length !== 0 : raw.context === "peon_terminal")) invalidResponse();
  return { ...reviewPolicy(raw), grantRevision: raw.grantRevision, workspace: raw.workspace, purpose: raw.purpose,
    provider: raw.provider, model: raw.model, endpoint: raw.endpoint, execution: raw.execution,
    context: raw.context, exclusions: raw.exclusions, disclosureVersion: raw.disclosureVersion };
}
function view(raw: unknown): PrivacyAuthorityView {
  if (!record(raw) || raw.dispatchIntegration !== "active") invalidResponse();
  const dispatchIntegration = raw.dispatchIntegration;
  if (raw.state === "stored" && expectedRevision(raw.revision) && typeof raw.locallyDenied === "boolean"
    && Array.isArray(raw.grants) && raw.grants.length <= 256 && (raw.revision !== null || raw.grants.length === 0)) {
    const grants = raw.grants.map(grant);
    if (new Set(grants.map(item => JSON.stringify(item.grantRevision))).size !== grants.length) invalidResponse();
    return { dispatchIntegration, state: raw.state, revision: raw.revision, locallyDenied: raw.locallyDenied, grants };
  }
  if (raw.state === "recovery-required" && pendingId(raw.pendingId))
    return { dispatchIntegration, state: raw.state, pendingId: raw.pendingId };
  if (raw.state === "corrupt" && bytes(raw.recoveryToken, 32))
    return { dispatchIntegration, state: raw.state, recoveryToken: raw.recoveryToken };
  return invalidResponse();
}

function parsePeonEndpoint(provider: string, rawEndpoint: unknown, invalidMessage: string): string | null {
  if (provider === "ollama") {
    if (!canonicalOrigin(rawEndpoint)) invalidResponse(invalidMessage);
    return rawEndpoint;
  }
  if (rawEndpoint !== null) invalidResponse(invalidMessage);
  return null;
}

function peonDisclosureFields<State extends "preview-only" | "review-ready">(
  raw: unknown,
  expectedState: State,
  invalidMessage: string,
): Omit<PeonDisclosurePreview, "state"> & { state: State } {
  if (!record(raw)
    || raw.state !== expectedState
    || raw.dispatchIntegration !== "active"
    || !text(raw.workspace, 4096)
    || raw.purpose !== "peon"
    || !text(raw.provider, 256)
    || !text(raw.model, 512)
    || !oneOf(raw.execution, ["local", "external", "unknown"] as const)
    || raw.automatic !== true
    || raw.context !== "peon_terminal"
    || !positiveInt(raw.disclosureVersion)
    || raw.terminalMayContainPrivateContent !== true
    || !record(raw.contextLimits)) invalidResponse(invalidMessage);
  const endpoint = parsePeonEndpoint(raw.provider, raw.endpoint, invalidMessage);
  const limits = raw.contextLimits;
  if (!positiveInt(limits.outputPrefixMaxScalars)
    || !positiveInt(limits.titleInstructionPrefixMaxScalars)
    || !positiveInt(limits.titleRecentOutputSuffixMaxScalars)
    || !positiveInt(limits.derivedPrReferenceMaxCount)
    || !positiveInt(limits.derivedPrReferenceMaxDigits)
    || !record(limits.derivedPrReferenceSource)
    || limits.derivedPrReferenceSource.outputAndFinalScan !== "full-available-terminal-output"
    || limits.derivedPrReferenceSource.title !== "full-user-instruction"
    || limits.titleIncludesContextualRefinementFlag !== true) invalidResponse(invalidMessage);
  return {
    state: expectedState,
    dispatchIntegration: raw.dispatchIntegration,
    workspace: raw.workspace,
    purpose: raw.purpose,
    provider: raw.provider,
    model: raw.model,
    endpoint,
    execution: raw.execution,
    automatic: raw.automatic,
    context: raw.context,
    disclosureVersion: raw.disclosureVersion,
    terminalMayContainPrivateContent: raw.terminalMayContainPrivateContent,
    contextLimits: {
      outputPrefixMaxScalars: limits.outputPrefixMaxScalars,
      titleInstructionPrefixMaxScalars: limits.titleInstructionPrefixMaxScalars,
      titleRecentOutputSuffixMaxScalars: limits.titleRecentOutputSuffixMaxScalars,
      derivedPrReferenceMaxCount: limits.derivedPrReferenceMaxCount,
      derivedPrReferenceMaxDigits: limits.derivedPrReferenceMaxDigits,
      derivedPrReferenceSource: {
        outputAndFinalScan: limits.derivedPrReferenceSource.outputAndFinalScan,
        title: limits.derivedPrReferenceSource.title,
      },
      titleIncludesContextualRefinementFlag: limits.titleIncludesContextualRefinementFlag,
    },
  };
}

function peonDisclosure(raw: unknown): PeonDisclosurePreview {
  const message = "Invalid Peon disclosure response";
  const preview = peonDisclosureFields(raw, "preview-only", message);
  if (record(raw) && Object.hasOwn(raw, "authorization")) {
    preview.authorization = authorizationStatus(raw.authorization, message, preview.provider);
  }
  if (record(raw) && Object.hasOwn(raw, "codexPolicy")) {
    preview.codexPolicy = previewPolicy(raw.codexPolicy, preview.provider, preview.authorization, message);
  }
  if (record(raw) && Object.hasOwn(raw, "claudePolicy")) {
    preview.claudePolicy = previewPolicy(raw.claudePolicy, preview.provider, preview.authorization, message, "claude-code");
  }
  return preview;
}

function previewPolicy(value: unknown, provider: string | undefined, status: unknown, message: string, expected = "codex"): UpdatePolicy {
  if (provider !== expected || status !== "authorized" || (value !== "exact" && value !== "verified")) {
    invalidResponse(message);
  }
  return value;
}

function authorizationStatus(value: unknown, message: string, provider?: string): AuthorizationStatus {
  if (value === "verification_failed" && provider === "claude-code") return value;
  if (!oneOf(value, ["authorized", "missing", "changed", "unavailable"] as const)) invalidResponse(message);
  return value;
}

function peonDisclosureReview(raw: unknown, updates: UpdateRequest): PeonDisclosureReview {
  const base = peonDisclosureFields(raw, "review-ready", "Invalid Peon disclosure review response");
  if (!record(raw) || !expectedRevision(raw.expectedRevision) || !bytes(raw.reviewToken, 32)) {
    invalidResponse("Invalid Peon disclosure review response");
  }
  return {
    ...base,
    ...reviewPolicy(raw, updates),
    expectedRevision: raw.expectedRevision && [...raw.expectedRevision],
    reviewToken: [...raw.reviewToken],
  };
}

const TASKMASTER_PURPOSE_KEYS = [
  "purpose", "automatic", "provider", "model", "endpoint", "execution",
  "context", "exclusions", "disclosureVersion", "includesSignedReferenceKnowledge",
  "existingWorkflowApprovalGatesRetained", "contextLimits",
];
const TASKMASTER_OLLAMA_LIMIT_KEYS = [
  "maxWorkflowObservations", "maxProposedRecommendations", "includesRollupSnapshots",
  "maxRollupInputBytes", "repositoryFilesEnabled", "maxFiles", "maxSingleFileBytes",
  "maxRangeBytes", "maxRanges", "maxTotalBytes", "maxDepth", "maxPaths",
  "maxCatalogPaths", "maxCatalogBytes",
];
const TASKMASTER_CLI_LIMIT_KEYS = [
  "mode", "reasoningEffort", "maxWorkflowObservations", "maxObservationDescriptionChars",
  "maxObservationEvidenceChars", "embeddedBrainPageBudgetBytes", "maxBackgroundRunsPerDay",
  "backgroundCooldownMinutes", "cliDirectReadOnlyRepositoryInspection", "sidecarFileCapsEnforced",
];

function taskmasterReviewPurpose(raw: unknown): TaskmasterReviewPurpose {
  if (raw === "taskmaster_manual" || raw === "taskmaster_background") return raw;
  throw new Error("Invalid Taskmaster disclosure review request");
}

function assertOllamaRepoLimits(
  limits: TaskmasterOllamaContextLimits,
  context: TaskmasterPurposeDisclosure["context"],
  expectedPurpose: TaskmasterReviewPurpose,
  invalidMessage: string,
): void {
  if (context === "session_observations") {
    const allZero = limits.repositoryFilesEnabled === false
      && limits.maxFiles === 0 && limits.maxSingleFileBytes === 0
      && limits.maxRangeBytes === 0 && limits.maxRanges === 0
      && limits.maxTotalBytes === 0 && limits.maxDepth === 0
      && limits.maxPaths === 0 && limits.maxCatalogPaths === 0
      && limits.maxCatalogBytes === 0;
    if (!allZero) invalidResponse(invalidMessage);
    return;
  }
  const hasPositiveRepoLimits = limits.repositoryFilesEnabled === true
    && positiveInt(limits.maxFiles) && positiveInt(limits.maxSingleFileBytes)
    && positiveInt(limits.maxRangeBytes) && positiveInt(limits.maxRanges)
    && positiveInt(limits.maxTotalBytes) && positiveInt(limits.maxDepth)
    && positiveInt(limits.maxPaths);
  if (!hasPositiveRepoLimits) invalidResponse(invalidMessage);
  const catalogValid = expectedPurpose === "taskmaster_background"
    ? limits.maxCatalogPaths === 0 && limits.maxCatalogBytes === 0
    : positiveInt(limits.maxCatalogPaths) && positiveInt(limits.maxCatalogBytes);
  if (!catalogValid) invalidResponse(invalidMessage);
}

function validateTaskmasterOllamaLimits(
  rawEndpoint: unknown,
  limits: Record<string, unknown>,
  context: TaskmasterPurposeDisclosure["context"],
  expectedPurpose: TaskmasterReviewPurpose,
  invalidMessage: string,
): { endpoint: string; limits: TaskmasterOllamaContextLimits } {
  if (!canonicalOrigin(rawEndpoint) || !exactKeys(limits, TASKMASTER_OLLAMA_LIMIT_KEYS)) {
    invalidResponse(invalidMessage);
  }
  if (!positiveInt(limits.maxWorkflowObservations)
    || !positiveInt(limits.maxProposedRecommendations)
    || limits.includesRollupSnapshots !== true
    || !positiveInt(limits.maxRollupInputBytes)
    || typeof limits.repositoryFilesEnabled !== "boolean"
    || !nonNegativeInt(limits.maxFiles)
    || !nonNegativeInt(limits.maxSingleFileBytes)
    || !nonNegativeInt(limits.maxRangeBytes)
    || !nonNegativeInt(limits.maxRanges)
    || !nonNegativeInt(limits.maxTotalBytes)
    || !nonNegativeInt(limits.maxDepth)
    || !nonNegativeInt(limits.maxPaths)
    || !nonNegativeInt(limits.maxCatalogPaths)
    || !nonNegativeInt(limits.maxCatalogBytes)) invalidResponse(invalidMessage);
  const validatedLimits: TaskmasterOllamaContextLimits = {
    maxWorkflowObservations: limits.maxWorkflowObservations,
    maxProposedRecommendations: limits.maxProposedRecommendations,
    includesRollupSnapshots: limits.includesRollupSnapshots,
    maxRollupInputBytes: limits.maxRollupInputBytes,
    repositoryFilesEnabled: limits.repositoryFilesEnabled,
    maxFiles: limits.maxFiles,
    maxSingleFileBytes: limits.maxSingleFileBytes,
    maxRangeBytes: limits.maxRangeBytes,
    maxRanges: limits.maxRanges,
    maxTotalBytes: limits.maxTotalBytes,
    maxDepth: limits.maxDepth,
    maxPaths: limits.maxPaths,
    maxCatalogPaths: limits.maxCatalogPaths,
    maxCatalogBytes: limits.maxCatalogBytes,
  };
  assertOllamaRepoLimits(validatedLimits, context, expectedPurpose, invalidMessage);
  return { endpoint: rawEndpoint, limits: validatedLimits };
}

function validateTaskmasterCliLimits(
  raw: { endpoint: unknown; context: string; exclusions: unknown[]; disclosureVersion: number },
  limits: Record<string, unknown>,
  expectedPurpose: TaskmasterReviewPurpose,
  invalidMessage: string,
): TaskmasterCliContextLimits {
  if (raw.endpoint !== null
    || raw.context !== "source_code"
    || raw.exclusions.length !== 0
    || raw.disclosureVersion < 2
    || !exactKeys(limits, TASKMASTER_CLI_LIMIT_KEYS)
    || limits.mode !== "cli_read_only"
    || !(limits.reasoningEffort === null || text(limits.reasoningEffort, 64))
    || !positiveInt(limits.maxWorkflowObservations)
    || !positiveInt(limits.maxObservationDescriptionChars)
    || !positiveInt(limits.maxObservationEvidenceChars)
    || !positiveInt(limits.embeddedBrainPageBudgetBytes)
    || !nonNegativeInt(limits.maxBackgroundRunsPerDay)
    || !nonNegativeInt(limits.backgroundCooldownMinutes)
    || limits.cliDirectReadOnlyRepositoryInspection !== true
    || limits.sidecarFileCapsEnforced !== false) {
    invalidResponse(invalidMessage);
  }
  const backgroundCadenceValid = expectedPurpose === "taskmaster_background"
    ? positiveInt(limits.maxBackgroundRunsPerDay) && positiveInt(limits.backgroundCooldownMinutes)
    : limits.maxBackgroundRunsPerDay === 0 && limits.backgroundCooldownMinutes === 0;
  if (!backgroundCadenceValid) invalidResponse(invalidMessage);
  return {
    mode: limits.mode,
    reasoningEffort: limits.reasoningEffort,
    maxWorkflowObservations: limits.maxWorkflowObservations,
    maxObservationDescriptionChars: limits.maxObservationDescriptionChars,
    maxObservationEvidenceChars: limits.maxObservationEvidenceChars,
    embeddedBrainPageBudgetBytes: limits.embeddedBrainPageBudgetBytes,
    maxBackgroundRunsPerDay: limits.maxBackgroundRunsPerDay,
    backgroundCooldownMinutes: limits.backgroundCooldownMinutes,
    cliDirectReadOnlyRepositoryInspection: limits.cliDirectReadOnlyRepositoryInspection,
    sidecarFileCapsEnforced: limits.sidecarFileCapsEnforced,
  };
}

function taskmasterPurposeDisclosure(
  raw: unknown,
  expectedPurpose: TaskmasterReviewPurpose,
  invalidMessage: string,
  allowExtraTopLevel = false,
): TaskmasterPurposeDisclosure {
  if (!record(raw)
    || (!allowExtraTopLevel && !exactKeys(raw, TASKMASTER_PURPOSE_KEYS))
    || raw.purpose !== expectedPurpose
    || raw.automatic !== (expectedPurpose === "taskmaster_background")
    || !oneOf(raw.provider, ["ollama", "codex", "claude-code"] as const)
    || !text(raw.model, 512)
    || !oneOf(raw.execution, ["local", "external", "unknown"] as const)
    || !oneOf(raw.context, ["session_observations", "workflow", "source_code"] as const)
    || !Array.isArray(raw.exclusions) || raw.exclusions.length > 64
    || !raw.exclusions.every(item => text(item, 512))
    || !positiveInt(raw.disclosureVersion)
    || raw.includesSignedReferenceKnowledge !== true
    || raw.existingWorkflowApprovalGatesRetained !== true
    || !record(raw.contextLimits)) invalidResponse(invalidMessage);

  const limits = raw.contextLimits;
  let validatedEndpoint: string | null;
  let validatedLimits: TaskmasterContextLimits;

  if (raw.provider === "ollama") {
    const validated = validateTaskmasterOllamaLimits(raw.endpoint, limits, raw.context, expectedPurpose, invalidMessage);
    validatedEndpoint = validated.endpoint;
    validatedLimits = validated.limits;
  } else {
    validatedEndpoint = null;
    validatedLimits = validateTaskmasterCliLimits(
      { endpoint: raw.endpoint, context: raw.context, exclusions: raw.exclusions, disclosureVersion: raw.disclosureVersion },
      limits,
      expectedPurpose,
      invalidMessage,
    );
  }

  return {
    purpose: expectedPurpose,
    automatic: raw.automatic,
    provider: raw.provider,
    model: raw.model,
    endpoint: validatedEndpoint,
    execution: raw.execution,
    context: raw.context,
    exclusions: [...raw.exclusions],
    disclosureVersion: raw.disclosureVersion,
    includesSignedReferenceKnowledge: raw.includesSignedReferenceKnowledge,
    existingWorkflowApprovalGatesRetained: raw.existingWorkflowApprovalGatesRetained,
    contextLimits: validatedLimits,
  };
}

function taskmasterDisclosure(raw: unknown): TaskmasterDisclosurePreview {
  const invalidMessage = "Invalid Taskmaster disclosure response";
  if (!record(raw)
    || !exactKeys(raw, ["state", "dispatchIntegration", "workspace", "manual", "background",
      ...["manualAuthorization", "backgroundAuthorization", "manualCodexPolicy", "backgroundCodexPolicy", "manualClaudePolicy", "backgroundClaudePolicy"].filter(key => Object.hasOwn(raw, key))])
    || raw.state !== "preview-only"
    || raw.dispatchIntegration !== "active"
    || !text(raw.workspace, 4096)) invalidResponse(invalidMessage);
  const manual = raw.manual === null ? null : taskmasterPurposeDisclosure(raw.manual, "taskmaster_manual", invalidMessage);
  const background = raw.background === null ? null : taskmasterPurposeDisclosure(raw.background, "taskmaster_background", invalidMessage);
  if (manual === null && background === null) invalidResponse(invalidMessage);
  return {
    state: raw.state,
    dispatchIntegration: raw.dispatchIntegration,
    workspace: raw.workspace,
    manual,
    background,
    ...(Object.hasOwn(raw, "manualCodexPolicy") && {
      manualCodexPolicy: previewPolicy(raw.manualCodexPolicy, manual?.provider, raw.manualAuthorization, invalidMessage),
    }),
    ...(Object.hasOwn(raw, "backgroundCodexPolicy") && {
      backgroundCodexPolicy: previewPolicy(raw.backgroundCodexPolicy, background?.provider, raw.backgroundAuthorization, invalidMessage),
    }),
    ...(Object.hasOwn(raw, "manualClaudePolicy") && {
      manualClaudePolicy: previewPolicy(raw.manualClaudePolicy, manual?.provider, raw.manualAuthorization, invalidMessage, "claude-code"),
    }),
    ...(Object.hasOwn(raw, "backgroundClaudePolicy") && {
      backgroundClaudePolicy: previewPolicy(raw.backgroundClaudePolicy, background?.provider, raw.backgroundAuthorization, invalidMessage, "claude-code"),
    }),
    ...(Object.hasOwn(raw, "manualAuthorization") && {manualAuthorization: authorizationStatus(raw.manualAuthorization, invalidMessage, manual?.provider)}),
    ...(Object.hasOwn(raw, "backgroundAuthorization") && {backgroundAuthorization: authorizationStatus(raw.backgroundAuthorization, invalidMessage, background?.provider)}),
  };
}

function taskmasterDisclosureReview(raw: unknown, expectedPurpose: TaskmasterReviewPurpose, updates: UpdateRequest): TaskmasterDisclosureReview {
  const invalidMessage = "Invalid Taskmaster disclosure review response";
  if (!record(raw)
    || !exactKeys(raw, ["state", "dispatchIntegration", "workspace", ...TASKMASTER_PURPOSE_KEYS, "expectedRevision", "reviewToken", ...["canTrustCodexUpdates","verifiedCodexVersion","canTrustClaudeUpdates","verifiedClaudeVersion"].filter(key => Object.hasOwn(raw,key))])
    || raw.state !== "review-ready"
    || raw.dispatchIntegration !== "active"
    || !text(raw.workspace, 4096)
    || !expectedRevision(raw.expectedRevision)
    || !bytes(raw.reviewToken, 32)) invalidResponse(invalidMessage);
  const disclosure = taskmasterPurposeDisclosure(raw, expectedPurpose, invalidMessage, true);
  return {
    state: raw.state,
    dispatchIntegration: raw.dispatchIntegration,
    workspace: raw.workspace,
    ...disclosure,
    ...reviewPolicy(raw, updates),
    expectedRevision: raw.expectedRevision && [...raw.expectedRevision],
    reviewToken: [...raw.reviewToken],
  };
}

function current(context: PrivacyContext): void {
  context.assertCurrent();
  if (context.signal.aborted) throw new Error("Sidecar changed; refresh stored provider authority");
}
function assertAvailable(context: PrivacyContext, unavailableMessage: string): void {
  if (!Number.isInteger(context.port) || context.port < 1 || context.port > 65535 || !context.token) {
    throw new Error(unavailableMessage);
  }
}
async function readJsonBody(response: Response, context: PrivacyContext, failurePrefix: string, invalidMessage: string): Promise<unknown> {
  try {
    current(context);
  } catch (err) {
    await response.body?.cancel().catch(() => {});
    throw err;
  }
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    throw new Error(`${failurePrefix} (${response.status})`);
  }
  if (!response.body) return invalidResponse(invalidMessage);
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0, complete = false;
  try {
    while (true) {
      current(context);
      const { done, value } = await reader.read();
      current(context);
      if (done) { complete = true; break; }
      if (value.byteLength > MAX_RESPONSE - size) throw new Error(`${failurePrefix} response too large`);
      size += value.byteLength;
      chunks.push(value);
    }
    try { return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks, size))); }
    catch { return invalidResponse(invalidMessage); }
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}
type PreferenceRevocation = { action: "revokePeon"; expectedRevision: PrivacyRevision | null };

async function request(context: PrivacyContext, payload: PrivacyAuthorityMutation | PreferenceRevocation | undefined, fetcher: SidecarFetchImpl): Promise<PrivacyAuthorityView> {
  current(context);
  assertAvailable(context, "Privacy authority unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/authority"), {
    method: payload ? "POST" : "GET",
    headers: { "x-orkworks-open-plan-token": context.token, ...(payload ? { "Content-Type": "application/json" } : {}) },
    ...(payload ? { body: JSON.stringify(payload) } : {}),
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = view(await readJsonBody(response, context, "Privacy authority request failed", "Invalid privacy authority response"));
  current(context);
  if (payload && (result.state !== "stored" || result.revision === null)) return invalidResponse();
  return result;
}
async function requestPeonDisclosure(context: PrivacyContext, fetcher: SidecarFetchImpl): Promise<PeonDisclosurePreview> {
  current(context);
  assertAvailable(context, "Peon disclosure unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/peon-disclosure"), {
    method: "GET",
    headers: { "x-orkworks-open-plan-token": context.token, "x-orkworks-codex-policy": "1", "x-orkworks-claude-policy": "1" },
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = peonDisclosure(await readJsonBody(response, context, "Peon disclosure request failed", "Invalid Peon disclosure response"));
  current(context);
  return result;
}
function updateFields(updates: UpdateRequest) {
  if (updates === "claude-code") return { trustVerifiedClaudeUpdates: true };
  return updates ? { trustVerifiedCodexUpdates: true } : {};
}

function updateRequest(value: unknown): UpdateRequest {
  // Extra renderer arguments historically request an exact review.
  return value === "claude-code" ? value : value === true;
}

async function requestPeonDisclosureReview(context: PrivacyContext, fetcher: SidecarFetchImpl, updates: UpdateRequest): Promise<PeonDisclosureReview> {
  current(context);
  assertAvailable(context, "Peon disclosure review unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/peon-disclosure/review"), {
    method: "POST",
    headers: { "x-orkworks-open-plan-token": context.token, "x-orkworks-claude-policy": "1", "Content-Type": "application/json" },
    body: JSON.stringify(updateFields(updates)),
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = peonDisclosureReview(await readJsonBody(response, context, "Peon disclosure review request failed", "Invalid Peon disclosure review response"), updates);
  current(context);
  return result;
}
async function requestTaskmasterDisclosure(context: PrivacyContext, fetcher: SidecarFetchImpl): Promise<TaskmasterDisclosurePreview> {
  current(context);
  assertAvailable(context, "Taskmaster disclosure unavailable");
  // The sidecar verifies on-request and automatic permissions sequentially.
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/taskmaster-disclosure"), {
    method: "GET",
    headers: { "x-orkworks-open-plan-token": context.token, "x-orkworks-codex-policy": "1", "x-orkworks-claude-policy": "1" },
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(30_000)]),
  });
  const result = taskmasterDisclosure(await readJsonBody(response, context, "Taskmaster disclosure request failed", "Invalid Taskmaster disclosure response"));
  current(context);
  return result;
}
async function requestTaskmasterDisclosureReview(
  context: PrivacyContext,
  purpose: TaskmasterReviewPurpose,
  fetcher: SidecarFetchImpl,
  updates: UpdateRequest,
): Promise<TaskmasterDisclosureReview> {
  current(context);
  assertAvailable(context, "Taskmaster disclosure review unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/taskmaster-disclosure/review"), {
    method: "POST",
    headers: { "x-orkworks-open-plan-token": context.token, "x-orkworks-claude-policy": "1", "Content-Type": "application/json" },
    body: JSON.stringify({ purpose, ...updateFields(updates) }),
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = taskmasterDisclosureReview(
    await readJsonBody(response, context, "Taskmaster disclosure review request failed", "Invalid Taskmaster disclosure review response"),
    purpose, updates,
  );
  current(context);
  return result;
}

// Internal desktop preference transaction only, never accepted by renderer IPC.
export async function revokePeonBeforePreferenceChange(context: PrivacyContext, fetcher: SidecarFetchImpl = fetch): Promise<void> {
  const observed = await request(context, undefined, fetcher);
  if (observed.state !== "stored") throw new Error("Peon authority requires recovery before changing provider preferences");
  const revoked = await request(context, { action: "revokePeon", expectedRevision: observed.revision }, fetcher);
  if (revoked.state !== "stored" || revoked.locallyDenied || revoked.grants.some(grant => grant.purpose === "peon")) {
    throw new Error("Peon authority could not be durably revoked");
  }
}

export function installPrivacyAuthorityIpc(deps: PrivacyAuthorityIpcDependencies): void {
  const fetcher = deps.fetcher ?? fetch;
  deps.handle("get-privacy-authority", async () => deps.withReady(context => request(context, undefined, fetcher)));
  deps.handle("get-peon-disclosure", async () => deps.withReady(async context => {
    // The sidecar needs the applied selection, even for a read-only preview.
    await deps.pendingPeonRestore();
    return requestPeonDisclosure(context, fetcher);
  }));
  deps.handle("prepare-peon-disclosure-review", async (_event, updates) =>
    deps.withReady(context => deps.enqueueSettingsWrite(async () => {
      deps.assertPeonSettingsRestored();
      return requestPeonDisclosureReview(context, fetcher, updateRequest(updates));
    })));
  deps.handle("get-taskmaster-disclosure", async () => deps.withReady(context => requestTaskmasterDisclosure(context, fetcher)));
  deps.handle("prepare-taskmaster-disclosure-review", async (_event, rawPurpose, updates) => {
    const purpose = taskmasterReviewPurpose(rawPurpose);
    return deps.withReady(context => deps.enqueueSettingsWrite(() => requestTaskmasterDisclosureReview(context, purpose, fetcher, updateRequest(updates))));
  });
  deps.handle("mutate-privacy-authority", async (_event, raw) => {
    const payload = mutation(raw);
    // Capture the ready generation before waiting on the settings queue.
    return deps.withReady(context => deps.enqueueSettingsWrite(async () => {
      if (payload.action === "approvePeon") deps.assertPeonSettingsRestored();
      const dispatch = () => request(context, payload, fetcher);
      const changesPeon = payload.action !== "approveTaskmasterManual" && payload.action !== "approveTaskmasterBackground";
      if (changesPeon && deps.duringPeonAuthorityChange) {
        current(context);
        return deps.duringPeonAuthorityChange(dispatch);
      }
      return dispatch();
    }));
  });
}
