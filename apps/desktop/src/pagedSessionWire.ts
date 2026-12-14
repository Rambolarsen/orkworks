// Read DTOs for the approved SQLite session-view protocol.
export const SESSION_READ_PROTOCOL = 2;
export const LIVE_BYTES = 32 * 1024 * 1024;
export const HISTORY_BYTES = 256 * 1024;
export const HISTORY_LIMIT = 50;
const SUMMARY_BYTES = 8 * 1024;
const LIVE_LIMIT = (LIVE_BYTES - 16 * 1024) / SUMMARY_BYTES;
const MAX_GENERATION = "9223372036854775807";
const MAX_REVISION = "18446744073709551615";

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
const sessionId = (value: unknown): value is string =>
  typeof value === "string" && /^[A-Za-z0-9_-]{1,256}$/.test(value);
function compareDecimal(left: string, right: string): number {
  return left.length - right.length || (left < right ? -1 : left > right ? 1 : 0);
}

const decimal = (value: unknown, maximum: string): value is string =>
  typeof value === "string" && value.length <= maximum.length
  && /^(0|[1-9][0-9]*)$/.test(value) && compareDecimal(value, maximum) <= 0;
const nullableString = (value: unknown) => value === null || typeof value === "string";

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return invalid();
  return value as Record<string, unknown>;
}

function fitsUtf8(text: string, limit: number): boolean {
  if (text.length > limit) return false;
  if (text.length * 3 <= limit) return true;
  let bytes = 0;
  for (const symbol of text) {
    const code = symbol.codePointAt(0)!;
    bytes += code <= 0x7f ? 1 : code <= 0x7ff ? 2 : code <= 0xffff ? 3 : 4;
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
      || (row.state !== "active" && row.state !== "closed" && row.state !== "archived" && row.state !== "unknown")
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

interface StreamUpdate {
  live?: readonly LiveSummary[];
  historyGeneration?: string;
}

export function createPagedSessionStream() {
  let cursor: { instance: string; sequence: number; historyGeneration: string } | undefined;
  let baseline = new Map<string, LiveSummary>();

  return (text: unknown): StreamUpdate => {
    if (typeof text !== "string" || !fitsUtf8(text, LIVE_BYTES)) return invalid();
    const frame = record(JSON.parse(text));
    if (frame.version !== SESSION_READ_PROTOCOL || typeof frame.instance !== "string" || !frame.instance
      || typeof frame.sequence !== "number" || !Number.isSafeInteger(frame.sequence) || frame.sequence < 0
      || typeof frame.reset !== "boolean") return invalid();

    const changed = liveRows(frame.changed);
    const removed = frame.removed;
    if (!Array.isArray(removed) || removed.length > LIVE_LIMIT || !removed.every(sessionId)
      || new Set(removed).size !== removed.length) return invalid();

    const history = frame.history_changed;
    if (history !== undefined && (!decimal(history, MAX_GENERATION)
      || (cursor && compareDecimal(history, cursor.historyGeneration) <= 0))) return invalid();
    const liveChanged = frame.reset || changed.length > 0 || removed.length > 0;
    if (frame.reset) {
      if (cursor || frame.sequence !== 0 || frame.base !== undefined || removed.length || history === undefined) return invalid();
    } else if (!cursor || cursor.instance !== frame.instance || frame.base !== cursor.sequence
      || frame.sequence !== cursor.sequence + 1 || (!changed.length && !removed.length && history === undefined)) {
      return invalid();
    }
    const historyGeneration = history ?? cursor?.historyGeneration;
    if (historyGeneration === undefined) return invalid();

    const next = liveChanged ? new Map(baseline) : baseline;
    const removedIds = new Set(removed);
    for (const id of removed) if (!next.delete(id)) return invalid();
    for (const row of changed) {
      if (removedIds.has(row.id)) return invalid();
      next.set(row.id, row);
    }
    if (next.size > LIVE_LIMIT) return invalid();

    baseline = next;
    cursor = { instance: frame.instance, sequence: frame.sequence, historyGeneration };
    return {
      ...(liveChanged ? {
        live: [...next.values()].sort((a, b) => b.recency - a.recency || (a.id < b.id ? 1 : a.id > b.id ? -1 : 0)),
      } : {}),
      ...(history === undefined ? {} : { historyGeneration: history }),
    };
  };
}

/** Bound bytes before parsing and reject a truncated or invalid UTF-8 document. */
export async function readSessionJson(response: Response, limit: number): Promise<unknown> {
  if (!response.ok || !response.body) {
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
