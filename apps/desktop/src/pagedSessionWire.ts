// Read DTOs for the approved SQLite session-view protocol.
export const SESSION_READ_PROTOCOL = 2;
export const SESSION_READ_PROTOCOL_HEADER = "x-orkworks-session-read-protocol";
export const SESSION_READ_UPGRADE_REQUIRED_REASON = "session_read_protocol_upgrade_required";
export const SESSION_READ_PROTOCOL_MISMATCH_REASON = "session_read_protocol_mismatch";
export const INVALID_SESSION_READ_PROTOCOL_REASON = "invalid_session_read_protocol";
export const INVALID_WORKSPACE_UPDATES_QUERY_REASON = "invalid_workspace_updates_query";
export const LIVE_BYTES = 32 * 1024 * 1024;
export const HISTORY_BYTES = 256 * 1024;
export const DETAIL_BYTES = 2 * 1024 * 1024;
export const HISTORY_LIMIT = 50;
const HISTORY_FILTER_BYTES = 4096;
const HISTORY_SEARCH_BYTES = 256;
const HISTORY_QUERY_MAX_BYTES = 48 * 1024;
const SUMMARY_BYTES = 8 * 1024;
const LIVE_LIMIT = (LIVE_BYTES - 16 * 1024) / SUMMARY_BYTES;
const MAX_GENERATION = "9223372036854775807";
const MAX_REVISION = "18446744073709551615";

export type PagedHistoryStateFilter = "all" | "active" | "closed" | "archived";
export type HistoryErrorReason = "invalid_history_query" | "history_too_large" | "history_unavailable";
export type DetailErrorReason =
  | "invalid_session_id"
  | "session_not_found"
  | "session_detail_too_large"
  | "session_detail_unavailable";
export type StorageErrorCategory =
  | "upgrade-required"
  | "protocol-mismatch"
  | "conflict"
  | "busy"
  | "disk-full"
  | "corrupt"
  | "too-large"
  | "invalid-query"
  | "unavailable";

export interface ProtocolUpgradeRequiredError {
  kind: "upgrade-required";
  reasonCode: typeof SESSION_READ_UPGRADE_REQUIRED_REASON;
  requiredProtocol: typeof SESSION_READ_PROTOCOL;
  supportedProtocols: readonly number[];
  upgradeHeader: string | null;
}

export interface ProtocolMismatchError {
  kind: "protocol-mismatch";
  reasonCode: typeof SESSION_READ_PROTOCOL_MISMATCH_REASON;
  storageFormat: number;
  supportedProtocols: readonly number[];
}

export type SessionReadProtocolRejection = ProtocolUpgradeRequiredError | ProtocolMismatchError;

const PROTOCOL_CONTROL_CHAR_PATTERN = /[\p{Cc}\p{Cf}]/u;

function hasExactOwnKeys(value: object, expected: readonly string[]): boolean {
  const keys = Reflect.ownKeys(value);
  return keys.length === expected.length && expected.every((key) => keys.includes(key));
}

function isProtocolNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 255;
}

function parseSupportedProtocols(value: unknown): number[] | null {
  if (!Array.isArray(value) || value.length === 0 || value.length > 16) return null;
  const seen = new Set<number>();
  const parsed: number[] = [];
  for (const item of value) {
    if (!isProtocolNumber(item) || seen.has(item)) return null;
    seen.add(item);
    parsed.push(item);
  }
  return parsed;
}

function sanitizeUpgradeHeader(value: string | null | undefined): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 128 || PROTOCOL_CONTROL_CHAR_PATTERN.test(trimmed)) return null;
  return trimmed;
}

export function parseSessionReadProtocolRejection(
  status: number,
  body: unknown,
  upgradeHeader?: string | null,
): SessionReadProtocolRejection | null {
  if (!body || typeof body !== "object" || Array.isArray(body)) return null;
  try {
    const raw = body as Record<string, unknown>;
    if (status === 426) {
      if (!hasExactOwnKeys(body, ["reasonCode", "requiredProtocol", "supportedProtocols"])) return null;
      if (raw.reasonCode !== SESSION_READ_UPGRADE_REQUIRED_REASON) return null;
      if (raw.requiredProtocol !== SESSION_READ_PROTOCOL) return null;
      const supportedProtocols = parseSupportedProtocols(raw.supportedProtocols);
      if (!supportedProtocols || !supportedProtocols.includes(SESSION_READ_PROTOCOL)) return null;
      return {
        kind: "upgrade-required",
        reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
        requiredProtocol: SESSION_READ_PROTOCOL,
        supportedProtocols,
        upgradeHeader: sanitizeUpgradeHeader(upgradeHeader),
      };
    }
    if (status === 409) {
      if (!hasExactOwnKeys(body, ["reasonCode", "storageFormat", "supportedProtocols"])) return null;
      if (raw.reasonCode !== SESSION_READ_PROTOCOL_MISMATCH_REASON) return null;
      if (!isProtocolNumber(raw.storageFormat)) return null;
      const supportedProtocols = parseSupportedProtocols(raw.supportedProtocols);
      if (!supportedProtocols) return null;
      return {
        kind: "protocol-mismatch",
        reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON,
        storageFormat: raw.storageFormat,
        supportedProtocols,
      };
    }
  } catch {
    return null;
  }
  return null;
}

export async function readSessionProtocolRejection(
  response: Response,
): Promise<SessionReadProtocolRejection | null> {
  if (response.status !== 426 && response.status !== 409) return null;
  try {
    const body = await readSessionJson(response, 1024, response.status);
    return parseSessionReadProtocolRejection(response.status, body, response.headers.get("upgrade"));
  } catch {
    return null;
  }
}
export interface PagedStorageNotice {
  category: StorageErrorCategory;
  retryable: boolean;
  reasonCode?: string;
  message: string;
}
export type PagedSessionAction = "close" | "archive" | "restore" | "delete" | "favorite" | "unfavorite";

export interface PagedSessionActionPrecondition {
  id: string;
  createdAt: string;
  organizationRevision: string;
  state: SessionSummary["state"];
  token: string;
}

export interface PagedHistoryQuery {
  state: PagedHistoryStateFilter;
  harness?: string;
  repository?: string;
  branch?: string;
  q?: string;
}

export type PagedHistoryQueryInput = Partial<PagedHistoryQuery>;

export interface SessionSummary {
  id: string;
  createdAt: string;
  revision: string;
  organizationRevision: string;
  state: "active" | "closed" | "archived" | "unknown";
  recency: number;
  title: string;
  summary: string | null;
  repository: string | null;
  branch: string | null;
  harness: string;
  model: string;
  nativeId: string | null;
  previewTruncated: boolean;
}

export type LiveSummary = SessionSummary & { lifecyclePhase: "creating" | "active" | "ending" };
export interface HistoryPage {
  rows: readonly SessionSummary[];
  cursor: string | null;
  hasMore: boolean;
  generation: string;
}

const invalid = (): never => { throw new Error("Invalid paged session response"); };
export const sessionId = (value: unknown): value is string =>
  typeof value === "string" && /^[A-Za-z0-9_-]{1,256}$/.test(value);
export function compareDecimal(left: string, right: string): number {
  if (left.length !== right.length) return left.length - right.length;
  if (left < right) return -1;
  if (left > right) return 1;
  return 0;
}

const decimal = (value: unknown, maximum: string): value is string =>
  typeof value === "string" && value.length <= maximum.length
  && /^(0|[1-9]\d*)$/.test(value) && compareDecimal(value, maximum) <= 0;
const nullableString = (value: unknown) => value === null || typeof value === "string";
const sessionState = (state: unknown): state is SessionSummary["state"] =>
  state === "active" || state === "closed" || state === "archived" || state === "unknown";

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return invalid();
  return value as Record<string, unknown>;
}

function utf8CodePointBytes(code: number): number {
  if (code <= 0x7f) return 1;
  if (code <= 0x7ff) return 2;
  if (code <= 0xffff) return 3;
  return 4;
}

function fitsUtf8(text: string, limit: number): boolean {
  if (text.length > limit) return false;
  if (text.length * 3 <= limit) return true;
  let bytes = 0;
  for (const symbol of text) {
    bytes += utf8CodePointBytes(symbol.codePointAt(0)!);
    if (bytes > limit) return false;
  }
  return true;
}

function rows(input: unknown, limit: number): SessionSummary[] {
  if (!Array.isArray(input) || input.length > limit) return invalid();
  const seen = new Set<string>();
  return input.map(value => {
    const row = record(value);
    if (!sessionId(row.id) || seen.has(row.id) || typeof row.createdAt !== "string" || !row.createdAt
      || !decimal(row.revision, MAX_REVISION) || !decimal(row.organizationRevision, MAX_REVISION)
      || !sessionState(row.state)
      || !Number.isInteger(row.recency) || typeof row.title !== "string"
      || typeof row.harness !== "string" || typeof row.model !== "string" || typeof row.previewTruncated !== "boolean"
      || !nullableString(row.summary) || !nullableString(row.repository)
      || !nullableString(row.branch) || !nullableString(row.nativeId)
      || !fitsUtf8(JSON.stringify(row), SUMMARY_BYTES)) return invalid();
    seen.add(row.id);
    return row as unknown as SessionSummary;
  });
}

function liveRows(input: unknown): LiveSummary[] {
  const live = rows(input, LIVE_LIMIT);
  if (live.some(row => {
    const phase = (row as Partial<LiveSummary>).lifecyclePhase;
    return phase !== "creating" && phase !== "active" && phase !== "ending";
  })) return invalid();
  return live as LiveSummary[];
}

export function decodeLiveResponse(input: unknown): LiveSummary[] {
  return liveRows(record(input).rows);
}

export function decodeHistoryPage(input: unknown): HistoryPage {
  const page = record(input);
  const entries = rows(page.rows, HISTORY_LIMIT);
  if (!decimal(page.generation, MAX_GENERATION) || typeof page.hasMore !== "boolean") return invalid();
  if (page.hasMore) {
    if (typeof page.cursor !== "string" || page.cursor.length > 2048
      || !/^[A-Za-z0-9_-]+$/.test(page.cursor) || !entries.length) return invalid();
  } else if (page.cursor !== null) {
    return invalid();
  }
  return { rows: entries, cursor: page.cursor, hasMore: page.hasMore, generation: page.generation };
}

export type ResourceAvailability =
  | "available"
  | "missing"
  | "unavailable"
  | "unsupported"
  | "not_checked";

export interface RecordedFacts {
  repository: string | null;
  branch: string | null;
  worktreeRoot: string | null;
  harness: string;
  model: string;
  summary: string | null;
  outcome: string | null;
  createdAt: string;
  lastActivityAt: string;
  nativeId: string | null;
}

export interface DetailAvailability {
  worktree: ResourceAvailability;
  plan: ResourceAvailability;
  replay: ResourceAvailability;
  nativeResume: ResourceAvailability;
  currentBranch?: string | null;
}

export interface SessionDetail {
  document: Readonly<Record<string, unknown>> & { id: string; createdAt: string; metadataRevision: string };
  recorded?: RecordedFacts;
  organization: { state: SessionSummary["state"]; revision: string };
  availability: DetailAvailability;
  actions: DetailActions;
}

/** What a session action needs. Without a token no action can be sent. */
export interface DetailActions {
  sessionActionToken: string | null;
  favorited: boolean;
  managedWorktree?: { root: string; branch: string; cleanupStatus: string };
}

const resourceAvailability = (value: unknown): value is ResourceAvailability =>
  value === "available"
  || value === "missing"
  || value === "unavailable"
  || value === "unsupported"
  || value === "not_checked";

function decodeRecordedFacts(input: unknown): RecordedFacts {
  const facts = record(input);
  if (!nullableString(facts.repository) || !nullableString(facts.branch)
    || !nullableString(facts.worktreeRoot) || typeof facts.harness !== "string"
    || typeof facts.model !== "string" || !nullableString(facts.summary)
    || !nullableString(facts.outcome) || typeof facts.createdAt !== "string" || !facts.createdAt
    || typeof facts.lastActivityAt !== "string"
    || !nullableString(facts.nativeId)) return invalid();
  return {
    repository: facts.repository as string | null,
    branch: facts.branch as string | null,
    worktreeRoot: facts.worktreeRoot as string | null,
    harness: facts.harness,
    model: facts.model,
    summary: facts.summary as string | null,
    outcome: facts.outcome as string | null,
    createdAt: facts.createdAt,
    lastActivityAt: facts.lastActivityAt,
    nativeId: facts.nativeId as string | null,
  };
}

function decodeDetailActions(input: unknown): DetailActions {
  // An unreadable organization has no token; a message says why.
  if (input === undefined) return { sessionActionToken: null, favorited: false };
  const actions = record(input);
  const token = actions.sessionActionToken ?? null;
  if (!nullableString(token) || (actions.favorited !== undefined && typeof actions.favorited !== "boolean")) return invalid();
  let managedWorktree: DetailActions["managedWorktree"];
  if (actions.managedWorktree != null) {
    const { root, branch, cleanupStatus } = record(actions.managedWorktree);
    if (typeof root !== "string" || typeof branch !== "string" || typeof cleanupStatus !== "string") return invalid();
    managedWorktree = { root, branch, cleanupStatus };
  }
  return {
    sessionActionToken: token as string | null,
    favorited: actions.favorited === true,
    ...(managedWorktree ? { managedWorktree } : {}),
  };
}

export function decodeSessionDetail(input: unknown): SessionDetail {
  const detail = record(input);
  const document = record(detail.document);
  const organization = record(detail.organization);
  const availability = record(detail.availability);
  if (!sessionId(document.id) || typeof document.createdAt !== "string" || !document.createdAt
    || !decimal(document.metadataRevision, MAX_REVISION)
    || !sessionState(organization.state) || !decimal(organization.revision, MAX_REVISION)
    || !resourceAvailability(availability.worktree) || !resourceAvailability(availability.plan)
    || !resourceAvailability(availability.replay) || !resourceAvailability(availability.nativeResume)
    || (availability.currentBranch !== undefined && !nullableString(availability.currentBranch))) return invalid();
  const decodedAvailability: DetailAvailability = {
    worktree: availability.worktree,
    plan: availability.plan,
    replay: availability.replay,
    nativeResume: availability.nativeResume,
    ...(availability.currentBranch !== undefined
      ? { currentBranch: availability.currentBranch as string | null }
      : {}),
  };
  return {
    document: { ...document, id: document.id, createdAt: document.createdAt, metadataRevision: document.metadataRevision },
    ...(detail.recorded !== undefined ? { recorded: decodeRecordedFacts(detail.recorded) } : {}),
    organization: { state: organization.state, revision: organization.revision },
    availability: decodedAvailability,
    actions: decodeDetailActions(detail.actions),
  };
}

interface StreamUpdate {
  live?: readonly LiveSummary[];
  historyGeneration?: string;
}

interface StreamCursor {
  instance: string;
  sequence: number;
  historyGeneration: string;
}

interface ParsedStreamFrame {
  instance: string;
  sequence: number;
  reset: boolean;
  base: unknown;
  changed: LiveSummary[];
  removed: string[];
  history: unknown;
}

function compareLiveSummaries(a: LiveSummary, b: LiveSummary): number {
  if (b.recency !== a.recency) return b.recency - a.recency;
  if (a.id < b.id) return 1;
  if (a.id > b.id) return -1;
  return 0;
}

function parseStreamFrame(text: unknown): ParsedStreamFrame {
  if (typeof text !== "string" || !fitsUtf8(text, LIVE_BYTES)) return invalid();
  const frame = record(JSON.parse(text));
  if (frame.version !== SESSION_READ_PROTOCOL || typeof frame.instance !== "string" || !frame.instance
    || typeof frame.sequence !== "number" || !Number.isSafeInteger(frame.sequence) || frame.sequence < 0
    || typeof frame.reset !== "boolean") return invalid();

  const changed = liveRows(frame.changed);
  const removed = frame.removed;
  if (!Array.isArray(removed) || removed.length > LIVE_LIMIT || !removed.every(sessionId)
    || new Set(removed).size !== removed.length) return invalid();

  return {
    instance: frame.instance,
    sequence: frame.sequence,
    reset: frame.reset,
    base: frame.base,
    changed,
    removed,
    history: frame.history_changed,
  };
}

function validateStreamHistoryGeneration(frame: ParsedStreamFrame, cursor: StreamCursor | undefined): string {
  const { history } = frame;
  if (history !== undefined) {
    if (!decimal(history, MAX_GENERATION)) return invalid();
    if (cursor && compareDecimal(history, cursor.historyGeneration) <= 0) return invalid();
  }
  if (frame.reset) {
    if (cursor || frame.sequence !== 0 || frame.base !== undefined || frame.removed.length || history === undefined) {
      return invalid();
    }
    return history as string;
  }
  if (!cursor) return invalid();
  if (cursor.instance !== frame.instance || frame.base !== cursor.sequence
    || frame.sequence !== cursor.sequence + 1
    || (!frame.changed.length && !frame.removed.length && history === undefined)) {
    return invalid();
  }
  return (history as string | undefined) ?? cursor.historyGeneration;
}

function applyLiveFrameDelta(
  baseline: Map<string, LiveSummary>,
  changed: readonly LiveSummary[],
  removed: readonly string[],
  liveChanged: boolean,
): Map<string, LiveSummary> {
  const next = liveChanged ? new Map(baseline) : baseline;
  const removedIds = new Set(removed);
  for (const id of removed) {
    if (!next.delete(id)) return invalid();
  }
  for (const row of changed) {
    if (removedIds.has(row.id)) return invalid();
    next.set(row.id, row);
  }
  if (next.size > LIVE_LIMIT) return invalid();
  return next;
}

export function createPagedSessionStream() {
  let cursor: StreamCursor | undefined;
  let baseline = new Map<string, LiveSummary>();

  return (text: unknown): StreamUpdate => {
    const frame = parseStreamFrame(text);
    const historyGeneration = validateStreamHistoryGeneration(frame, cursor);
    const liveChanged = frame.reset || frame.changed.length > 0 || frame.removed.length > 0;
    baseline = applyLiveFrameDelta(baseline, frame.changed, frame.removed, liveChanged);
    cursor = { instance: frame.instance, sequence: frame.sequence, historyGeneration };
    return {
      ...(liveChanged ? { live: [...baseline.values()].sort(compareLiveSummaries) } : {}),
      ...(frame.history === undefined ? {} : { historyGeneration: frame.history as string }),
    };
  };
}

export async function sessionReadErrorReason(response: Response): Promise<unknown> {
  return record(await readSessionJson(response, 1024, response.status)).reasonCode;
}

export function historyErrorForStatus(status: number, reason: unknown): HistoryErrorReason | undefined {
  if (status === 400 && reason === "invalid_history_query") return reason;
  if (status === 413 && reason === "history_too_large") return reason;
  if (status === 503 && reason === "history_unavailable") return reason;
  return undefined;
}

export function detailErrorForStatus(status: number, reason: unknown): DetailErrorReason | undefined {
  if (status === 400 && reason === "invalid_session_id") return reason;
  if (status === 404 && reason === "session_not_found") return reason;
  if (status === 413 && reason === "session_detail_too_large") return reason;
  if (status === 503 && reason === "session_detail_unavailable") return reason;
  return undefined;
}

interface StorageErrorRule {
  reasons: readonly string[];
  status?: number;
  category: StorageErrorCategory;
  retryable: boolean;
  message: string;
}

const STORAGE_ERROR_RULES: readonly StorageErrorRule[] = [
  {
    reasons: [SESSION_READ_UPGRADE_REQUIRED_REASON],
    status: 426,
    category: "upgrade-required",
    retryable: false,
    message: "This workspace requires an updated OrkWorks client to read session history. Restart or update OrkWorks to continue.",
  },
  {
    reasons: [SESSION_READ_PROTOCOL_MISMATCH_REASON],
    category: "protocol-mismatch",
    retryable: false,
    message: "Session read protocol does not match this workspace's storage format. Reopen the workspace or update OrkWorks.",
  },
  {
    reasons: ["storage_corrupt", "database_corrupt", "corrupt"],
    category: "corrupt",
    retryable: false,
    message: "Session storage could not be read cleanly and needs recovery. Active terminals remain usable.",
  },
  {
    reasons: ["disk_full", "storage_disk_full"],
    status: 507,
    category: "disk-full",
    retryable: false,
    message: "Session storage is out of disk space; the change was not saved. Free disk space and try again.",
  },
  {
    reasons: ["storage_busy", "database_busy", "queue_full"],
    status: 429,
    category: "busy",
    retryable: true,
    message: "Session storage is busy right now. Try again shortly; active terminals remain usable.",
  },
  {
    reasons: ["conflict", "history_changed", "stale_precondition"],
    status: 409,
    category: "conflict",
    retryable: true,
    message: "This session changed elsewhere; refresh the list and try again.",
  },
  {
    reasons: ["session_detail_too_large", "history_too_large", "too_large"],
    status: 413,
    category: "too-large",
    retryable: false,
    message: "The requested session data exceeds the safe read limit.",
  },
  {
    reasons: ["invalid_session_id"],
    category: "invalid-query",
    retryable: false,
    message: "The requested session identifier is not valid.",
  },
  {
    reasons: ["invalid_history_query", INVALID_SESSION_READ_PROTOCOL_REASON, INVALID_WORKSPACE_UPDATES_QUERY_REASON],
    status: 400,
    category: "invalid-query",
    retryable: false,
    message: "The current search query or filter is not supported. Adjust the filter and try again.",
  },
];

const DEFAULT_STORAGE_ERROR: Pick<PagedStorageNotice, "category" | "retryable" | "message"> = {
  category: "unavailable",
  retryable: true,
  message: "Session storage is temporarily unavailable; active terminals remain usable. Retry when storage recovers.",
};

function readStorageErrorMeta(input: unknown): { rawReason: string | undefined; status: number | undefined } {
  if (!input || typeof input !== "object") return { rawReason: undefined, status: undefined };
  const details = input as Record<string, unknown>;
  const rawReason = typeof details.reasonCode === "string" && details.reasonCode.length > 0
    ? details.reasonCode
    : undefined;
  const status = typeof details.status === "number" ? details.status : undefined;
  return { rawReason, status };
}

export function classifyPagedStorageError(input: unknown): PagedStorageNotice {
  const { rawReason, status } = readStorageErrorMeta(input);
  const matched = (rawReason !== undefined
    ? STORAGE_ERROR_RULES.find((rule) => rule.reasons.includes(rawReason))
    : undefined)
    ?? (status !== undefined
      ? STORAGE_ERROR_RULES.find((rule) => rule.status === status)
      : undefined)
    ?? DEFAULT_STORAGE_ERROR;
  return {
    category: matched.category,
    retryable: matched.retryable,
    ...(rawReason !== undefined ? { reasonCode: rawReason } : {}),
    message: matched.message,
  };
}

function hasForbiddenSearchChar(text: string): boolean {
  for (const symbol of text) {
    if ('"*:()^{}+'.includes(symbol)) return true;
    const code = symbol.codePointAt(0)!;
    const isControl = code <= 0x1f || (code >= 0x7f && code <= 0x9f);
    if (isControl && !/[\s\u0085]/.test(symbol)) return true;
  }
  return false;
}

export function normalizeHistoryQuery(input?: PagedHistoryQueryInput): PagedHistoryQuery {
  const query: PagedHistoryQuery = { state: (input?.state ?? "all") as PagedHistoryStateFilter };
  if (typeof input?.harness === "string" && input.harness.length > 0) query.harness = input.harness;
  if (typeof input?.repository === "string" && input.repository.length > 0) query.repository = input.repository;
  if (typeof input?.branch === "string" && input.branch.length > 0) query.branch = input.branch;
  if (typeof input?.q === "string") {
    if (!fitsUtf8(input.q, HISTORY_SEARCH_BYTES) || hasForbiddenSearchChar(input.q)) {
      query.q = input.q;
    } else {
      const trimmed = input.q.trim();
      if (trimmed.length > 0) query.q = trimmed;
    }
  }
  return query;
}

export function buildHistorySearchParams(query: PagedHistoryQuery, cursor?: string | null): URLSearchParams {
  const params = new URLSearchParams();
  params.set("limit", String(HISTORY_LIMIT));
  if (query.state === "closed" || query.state === "archived") params.set("state", query.state);
  if (query.harness !== undefined) params.set("harness", query.harness);
  if (query.repository !== undefined) params.set("repository", query.repository);
  if (query.branch !== undefined) params.set("branch", query.branch);
  if (query.q !== undefined) params.set("q", query.q);
  if (cursor != null) params.set("cursor", cursor);
  return params;
}

export function validateHistoryQuery(query: PagedHistoryQuery): HistoryErrorReason | null {
  if (query.state !== "all" && query.state !== "active" && query.state !== "closed" && query.state !== "archived") {
    return "invalid_history_query";
  }
  for (const value of [query.harness, query.repository, query.branch]) {
    if (value !== undefined && !fitsUtf8(value, HISTORY_FILTER_BYTES)) return "history_too_large";
  }
  if (query.q !== undefined) {
    if (!fitsUtf8(query.q, HISTORY_SEARCH_BYTES) || hasForbiddenSearchChar(query.q)) {
      return "invalid_history_query";
    }
    const words = query.q.split(/[\s\u0085]+/);
    if (words.some(word => word === "OR" || word === "AND" || word === "NOT" || word === "NEAR" || word.startsWith("-"))) {
      return "invalid_history_query";
    }
  }
  if (query.state !== "active" && buildHistorySearchParams(query).toString().length > HISTORY_QUERY_MAX_BYTES) {
    return "invalid_history_query";
  }
  return null;
}

export function historyQueryKey(query: PagedHistoryQuery): string {
  return JSON.stringify([query.state, query.harness ?? null, query.repository ?? null, query.branch ?? null, query.q ?? null]);
}

export function formatActionPreconditionToken(
  precondition: Omit<PagedSessionActionPrecondition, "token">,
): string {
  return JSON.stringify([
    precondition.id,
    precondition.createdAt,
    precondition.organizationRevision,
    precondition.state,
  ]);
}

export function actionPreconditionFromSummary(row: SessionSummary): PagedSessionActionPrecondition {
  const base = {
    id: row.id,
    createdAt: row.createdAt,
    organizationRevision: row.organizationRevision,
    state: row.state,
  };
  return { ...base, token: formatActionPreconditionToken(base) };
}

export function actionPreconditionFromDetail(detail: SessionDetail): PagedSessionActionPrecondition {
  const base = {
    id: detail.document.id,
    createdAt: detail.document.createdAt,
    organizationRevision: detail.organization.revision,
    state: detail.organization.state,
  };
  return { ...base, token: formatActionPreconditionToken(base) };
}

/** Bound bytes before parsing and reject a truncated or invalid UTF-8 document. */
export async function readSessionJson(response: Response, limit: number, allowStatus?: number): Promise<unknown> {
  if ((!response.ok && response.status !== allowStatus) || !response.body) {
    await response.body?.cancel().catch(() => {});
    return invalid();
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let bytes = 0, text = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return JSON.parse(text + decoder.decode());
      bytes += value.byteLength;
      if (bytes > limit) return invalid();
      text += decoder.decode(value, { stream: true });
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
}
