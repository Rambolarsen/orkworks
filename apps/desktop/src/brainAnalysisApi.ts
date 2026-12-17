// Renderer contract for single-flow Brain analysis (#3045 / ADR 0133),
// defined independently of Electron and Rust types to preserve the process boundary.

export type BrainAnalysisRunState = "idle" | "running" | "succeeded" | "failed" | "cancelled" | "blocked";

export interface BrainAnalysisConceptRating {
  conceptId: string;
  maturity: number | null;
  rationale: string;
  nextStep: string | null;
  evidencePaths: string[];
}

export interface BrainAnalysisSnapshot {
  id: string;
  startedAt: string;
  completedAt: string;
  provider: string;
  model: string;
  reasoningEffort: string | null;
  gitHead: string | null;
  bundleVersion: string;
  summary: string;
  concepts: BrainAnalysisConceptRating[];
  coverage: number;
  overallScore: number | null;
  recommendationIds: string[];
}

export interface BrainAnalysisFocusRequest {
  snapshotId: string;
  conceptId: string;
}

export interface BrainAnalysisRun {
  id: string;
  state: BrainAnalysisRunState;
  isManual: boolean;
  provider: string;
  model: string;
  reasoningEffort: string | null;
  startedAt: string;
  completedAt: string | null;
  error: string | null;
  blockedReason?: string | null;
  snapshotId: string | null;
  focusConceptId?: string | null;
  focusSnapshotId?: string | null;
  outcomeNote?: string | null;
  publishedRecommendationIds?: string[];
}

export interface BrainAnalysisStatus {
  workspacePath: string | null;
  configured: boolean;
  provider: string | null;
  model: string | null;
  reasoningEffort: string | null;
  backgroundEnabled: boolean;
  unavailableReason: string | null;
  privacyBlockedReason?: string | null;
  backgroundPrivacyBlockedReason?: string | null;
  bundleVersion: string | null;
  run: BrainAnalysisRun | null;
  latestSnapshot: BrainAnalysisSnapshot | null;
  previousSnapshot: BrainAnalysisSnapshot | null;
  snapshots: BrainAnalysisSnapshot[];
}

export interface BrainAnalysisAdmission {
  outcome: "started" | "already_running" | "unavailable" | "blocked";
  runId: string | null;
  reason: string | null;
  blockedReason?: string | null;
}

export interface BrainAnalysisCancelResult {
  cancelled: boolean;
  runId: string | null;
}

const VALID_RUN_STATES = new Set<BrainAnalysisRunState>([
  "idle",
  "running",
  "succeeded",
  "failed",
  "cancelled",
  "blocked",
]);

const VALID_ADMISSION_OUTCOMES = new Set<BrainAnalysisAdmission["outcome"]>([
  "started",
  "already_running",
  "unavailable",
  "blocked",
]);

function asObject(value: unknown, errorMessage: string): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(errorMessage);
  }
  return value as Record<string, unknown>;
}

function asRequiredString(value: unknown, errorMessage: string): string {
  if (typeof value !== "string") {
    throw new Error(errorMessage);
  }
  return value;
}

function asOptionalString(value: unknown, errorMessage: string): string | null {
  if (value === undefined || value === null) {
    return null;
  }
  if (typeof value !== "string") {
    throw new Error(errorMessage);
  }
  return value;
}

function asStringArray(value: unknown, errorMessage: string): string[] {
  if (value === undefined) {
    return [];
  }
  if (!Array.isArray(value) || value.some((item) => typeof item !== "string")) {
    throw new Error(errorMessage);
  }
  return [...value];
}

function parseConceptRating(value: unknown): BrainAnalysisConceptRating {
  const err = "Invalid Brain analysis concept";
  const row = asObject(value, err);
  const conceptId = asRequiredString(row.conceptId, err);
  if (!conceptId) {
    throw new Error(err);
  }
  let maturity: number | null;
  if (row.maturity === null) {
    maturity = null;
  } else if (Number.isInteger(row.maturity) && (row.maturity as number) >= 0 && (row.maturity as number) <= 4) {
    maturity = row.maturity as number;
  } else {
    throw new Error(err);
  }
  return {
    conceptId,
    maturity,
    rationale: asRequiredString(row.rationale, err),
    nextStep: asOptionalString(row.nextStep, err),
    evidencePaths: asStringArray(row.evidencePaths, err),
  };
}

function parseSnapshot(value: unknown): BrainAnalysisSnapshot {
  const err = "Invalid Brain analysis snapshot";
  const snap = asObject(value, err);
  const coverage = snap.coverage;
  if (!Number.isInteger(coverage) || (coverage as number) < 0 || (coverage as number) > 14) {
    throw new Error(err);
  }
  let overallScore: number | null;
  if (snap.overallScore === null) {
    overallScore = null;
  } else if (
    Number.isInteger(snap.overallScore)
    && (snap.overallScore as number) >= 0
    && (snap.overallScore as number) <= 100
  ) {
    overallScore = snap.overallScore as number;
  } else {
    throw new Error(err);
  }
  if (!Array.isArray(snap.concepts)) {
    throw new Error(err);
  }
  return {
    id: asRequiredString(snap.id, err),
    startedAt: asRequiredString(snap.startedAt, err),
    completedAt: asRequiredString(snap.completedAt, err),
    provider: asRequiredString(snap.provider, err),
    model: asRequiredString(snap.model, err),
    reasoningEffort: asOptionalString(snap.reasoningEffort, err),
    gitHead: asOptionalString(snap.gitHead, err),
    bundleVersion: asRequiredString(snap.bundleVersion, err),
    summary: asRequiredString(snap.summary, err),
    concepts: snap.concepts.map(parseConceptRating),
    coverage: coverage as number,
    overallScore,
    recommendationIds: asStringArray(snap.recommendationIds, err),
  };
}

function parseRun(value: unknown): BrainAnalysisRun {
  const err = "Invalid Brain analysis run";
  const run = asObject(value, err);
  if (typeof run.state !== "string" || !VALID_RUN_STATES.has(run.state as BrainAnalysisRunState)) {
    throw new Error(err);
  }
  if (typeof run.isManual !== "boolean") {
    throw new Error(err);
  }
  const blockedReason = asOptionalString(run.blockedReason, err);
  const focusConceptId = asOptionalString(run.focusConceptId, err);
  const focusSnapshotId = asOptionalString(run.focusSnapshotId, err);
  const outcomeNote = asOptionalString(run.outcomeNote, err);
  const publishedRecommendationIds = run.publishedRecommendationIds === undefined
    ? undefined
    : asStringArray(run.publishedRecommendationIds, err);
  return {
    id: asRequiredString(run.id, err),
    state: run.state as BrainAnalysisRunState,
    isManual: run.isManual,
    provider: asRequiredString(run.provider, err),
    model: asRequiredString(run.model, err),
    reasoningEffort: asOptionalString(run.reasoningEffort, err),
    startedAt: asRequiredString(run.startedAt, err),
    completedAt: asOptionalString(run.completedAt, err),
    error: asOptionalString(run.error, err),
    ...(blockedReason !== null ? { blockedReason } : {}),
    snapshotId: asOptionalString(run.snapshotId, err),
    ...(focusConceptId !== null ? { focusConceptId } : {}),
    ...(focusSnapshotId !== null ? { focusSnapshotId } : {}),
    ...(outcomeNote !== null ? { outcomeNote } : {}),
    ...(publishedRecommendationIds !== undefined ? { publishedRecommendationIds } : {}),
  };
}

export function parseBrainAnalysisStatus(
  value: unknown,
  expectedWorkspacePath?: string,
): BrainAnalysisStatus {
  const err = "Invalid Brain analysis status";
  const status = asObject(value, err);
  const workspacePath = asOptionalString(status.workspacePath, err);
  if (expectedWorkspacePath !== undefined && workspacePath !== expectedWorkspacePath) {
    throw new Error("Workspace changed; reload Recommendations");
  }
  if (typeof status.configured !== "boolean" || typeof status.backgroundEnabled !== "boolean") {
    throw new Error(err);
  }
  if (status.snapshots !== undefined && !Array.isArray(status.snapshots)) {
    throw new Error(err);
  }
  const privacyBlockedReason = asOptionalString(status.privacyBlockedReason, err);
  const backgroundPrivacyBlockedReason = asOptionalString(status.backgroundPrivacyBlockedReason, err);
  return {
    workspacePath,
    configured: status.configured,
    provider: asOptionalString(status.provider, err),
    model: asOptionalString(status.model, err),
    reasoningEffort: asOptionalString(status.reasoningEffort, err),
    backgroundEnabled: status.backgroundEnabled,
    unavailableReason: asOptionalString(status.unavailableReason, err),
    ...(privacyBlockedReason !== null ? { privacyBlockedReason } : {}),
    ...(backgroundPrivacyBlockedReason !== null ? { backgroundPrivacyBlockedReason } : {}),
    bundleVersion: asOptionalString(status.bundleVersion, err),
    run: status.run === undefined || status.run === null ? null : parseRun(status.run),
    latestSnapshot:
      status.latestSnapshot === undefined || status.latestSnapshot === null
        ? null
        : parseSnapshot(status.latestSnapshot),
    previousSnapshot:
      status.previousSnapshot === undefined || status.previousSnapshot === null
        ? null
        : parseSnapshot(status.previousSnapshot),
    snapshots: Array.isArray(status.snapshots) ? status.snapshots.map(parseSnapshot) : [],
  };
}

export function parseBrainAnalysisAdmission(value: unknown): BrainAnalysisAdmission {
  const err = "Invalid Brain analysis admission";
  const item = asObject(value, err);
  if (
    typeof item.outcome !== "string"
    || !VALID_ADMISSION_OUTCOMES.has(item.outcome as BrainAnalysisAdmission["outcome"])
  ) {
    throw new Error(err);
  }
  const blockedReason = asOptionalString(item.blockedReason, err);
  return {
    outcome: item.outcome as BrainAnalysisAdmission["outcome"],
    runId: asOptionalString(item.runId, err),
    reason: asOptionalString(item.reason, err),
    ...(blockedReason !== null ? { blockedReason } : {}),
  };
}

export function parseBrainAnalysisCancelResult(value: unknown): BrainAnalysisCancelResult {
  const err = "Invalid Brain analysis cancel result";
  const item = asObject(value, err);
  if (typeof item.cancelled !== "boolean") {
    throw new Error(err);
  }
  return {
    cancelled: item.cancelled,
    runId: asOptionalString(item.runId, err),
  };
}

function requirePreloadMethod<T>(value: T | undefined): T {
  if (typeof value !== "function") {
    throw new Error("Brain analysis IPC is unavailable");
  }
  return value;
}

export async function getBrainAnalysis(workspacePath: string): Promise<BrainAnalysisStatus> {
  const invoke = requirePreloadMethod(window.orkworks?.getBrainAnalysis);
  return parseBrainAnalysisStatus(await invoke(workspacePath), workspacePath);
}

export async function runBrainAnalysis(workspacePath: string): Promise<BrainAnalysisAdmission> {
  const invoke = requirePreloadMethod(window.orkworks?.runBrainAnalysis);
  return parseBrainAnalysisAdmission(await invoke(workspacePath));
}

export async function focusBrainAnalysis(
  workspacePath: string,
  request: BrainAnalysisFocusRequest,
): Promise<BrainAnalysisAdmission> {
  const invoke = requirePreloadMethod(window.orkworks?.focusBrainAnalysis);
  return parseBrainAnalysisAdmission(await invoke(workspacePath, request));
}

export async function cancelBrainAnalysis(workspacePath: string): Promise<BrainAnalysisCancelResult> {
  const invoke = requirePreloadMethod(window.orkworks?.cancelBrainAnalysis);
  return parseBrainAnalysisCancelResult(await invoke(workspacePath));
}
