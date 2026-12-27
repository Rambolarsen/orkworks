import { openBackendSocket } from "./backendAccess.ts";
import type { SessionInfo } from "./api.ts";
import type { PollScheduler } from "./sessionPolling.ts";

export const enrichmentFields = ["cwd", "worktreeBinding", "gitContextSource", "repoRoot", "branch", "dirty", "changedFiles", "lineChanges", "isWorktree", "conflictWarning", "recommendation", "hasOpenablePlan", "planDocuments"] as const;
const capability = "status-enrichment-v1";
function freshness(value: unknown) {
  const item = record(value);
  if (!["pending", "ready", "stale", "unavailable"].includes(String(item.state))
    || (item.checkedAt !== null && (typeof item.checkedAt !== "number" || !Number.isFinite(item.checkedAt)))) return invalid();
  return item as unknown as NonNullable<SessionInfo["enrichment"]>;
}
function enrichmentRevision(row: Record<string, unknown>): string {
  if (typeof row.enrichmentRevision !== "string" || !row.enrichmentRevision) return invalid();
  return row.enrichmentRevision;
}
function withoutEnrichment(row: SessionInfo): Record<string, unknown> {
  const copy: Record<string, unknown> = { ...row };
  for (const field of enrichmentFields) delete copy[field];
  delete copy.enrichment;
  return copy;
}
function enrichmentValueEqual(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true;
  if (left === null || right === null || typeof left !== "object" || typeof right !== "object") return false;
  return JSON.stringify(left) === JSON.stringify(right);
}
function sameEnrichment(
  old: SessionInfo,
  data: Record<string, unknown>,
  nextFreshness: NonNullable<SessionInfo["enrichment"]>,
): boolean {
  if (old.enrichment?.state !== nextFreshness.state || old.enrichment?.checkedAt !== nextFreshness.checkedAt) {
    return false;
  }
  const previous = old as unknown as Record<string, unknown>;
  for (const field of enrichmentFields) {
    if (!enrichmentValueEqual(previous[field], data[field])) return false;
  }
  return true;
}
interface Result { sessions?: SessionInfo[]; recommendationsInvalidated?: boolean }
const invalid = (): never => { throw new Error("Workspace update requires resynchronization"); };
const record = (value: unknown): Record<string, unknown> => {
  if (!value || typeof value !== "object" || Array.isArray(value)) return invalid();
  return value as Record<string, unknown>;
};
function rows(value: unknown): SessionInfo[] {
  if (!Array.isArray(value)) return invalid();
  const ids = new Set<string>();
  for (const valueRow of value) {
    const row = record(valueRow);
    for (const field of ["id", "label", "cwd", "created_at", "status", "lifecycle", "memoryState", "resumeStrategy"]) {
      if (typeof row[field] !== "string") return invalid();
    }
    if (!row.id || ids.has(row.id as string) || !["creating", "alive", "stopping", "dead"].includes(row.lifecycle as string)) return invalid();
    ids.add(row.id as string);
  }
  return value as SessionInfo[];
}
function ids(value: unknown): Set<string> {
  if (!Array.isArray(value)) return invalid();
  const result = new Set<string>();
  for (const id of value) {
    if (typeof id !== "string" || !id || result.has(id)) return invalid();
    result.add(id);
  }
  return result;
}

function readSnapshot(message: Record<string, unknown>) {
  const sessions = rows(message.sessions);
  if (message.capability === undefined) return { sessions, split: false };
  if (message.capability !== capability) return invalid();
  for (const row of sessions) {
    enrichmentRevision(row as unknown as Record<string, unknown>);
    freshness(row.enrichment);
  }
  return { sessions, split: true };
}

function statusRows(changed: unknown, previous: ReadonlyMap<string, SessionInfo>): SessionInfo[] {
  if (!Array.isArray(changed)) return invalid();
  return rows(changed.map(raw => {
    const status = record(raw);
    const revision = enrichmentRevision(status);
    if (enrichmentFields.some(key => key in status) || "enrichment" in status) return invalid();
    const old = previous.get(String(status.id));
    if (old?.enrichmentRevision !== revision) {
      return { ...status, cwd: "", enrichment: { state: "pending", checkedAt: null } };
    }
    const retained: Record<string, unknown> = {};
    for (const field of enrichmentFields) {
      if (field in old) retained[field] = old[field];
    }
    return { ...status, ...retained, enrichment: old.enrichment };
  }));
}

function applyEnrichment(changed: unknown, next: Map<string, SessionInfo>): SessionInfo[] {
  if (!Array.isArray(changed)) return invalid();
  const seen = new Set<string>();
  for (const raw of changed) {
    const update = record(raw), data = record(update.data);
    if (typeof update.id !== "string" || seen.has(update.id)) return invalid();
    seen.add(update.id);
    const old = next.get(update.id);
    if (!old || update.revision !== old.enrichmentRevision
      || Object.keys(data).some(key => !enrichmentFields.includes(key as typeof enrichmentFields[number]))) return invalid();
    const nextFreshness = freshness({ state: update.state, checkedAt: update.checkedAt });
    if (typeof data.cwd !== "string") return invalid();
    if (sameEnrichment(old, data, nextFreshness)) continue;
    const info = rows([{ ...withoutEnrichment(old), ...data, enrichment: nextFreshness }])[0];
    next.set(old.id, info);
  }
  return [...next.values()];
}

function applyDelta(message: Record<string, unknown>, baseline: SessionInfo[], split: boolean): SessionInfo[] {
  const next = new Map(baseline.map(row => [row.id, row]));
  if (split && message.type === "session-enrichment-delta") return applyEnrichment(message.changed, next);
  if (message.type !== (split ? "session-status-delta" : "sessions-delta")) return invalid();

  const changed = split ? statusRows(message.changed, next) : rows(message.changed);
  const removed = ids(message.removed);
  for (const id of removed) {
    if (!next.delete(id)) return invalid();
  }
  for (const row of changed) {
    if (removed.has(row.id)) return invalid();
    next.set(row.id, row);
  }
  if (message.order === undefined) return [...next.values()];
  const order = ids(message.order);
  if (order.size !== next.size) return invalid();
  return Array.from(order, id => next.get(id) ?? invalid());
}

/** Validate a whole message before committing either its baseline or cursor. */
export function createStreamState(workspacePath: string) {
  let identity: { instance: string; generation: number } | null = null;
  let sequence = -1;
  let baseline: SessionInfo[] = [];
  let split = false;
  return { apply(input: unknown): Result {
    const message = record(input);
    if (message.version !== 1 || message.workspace !== workspacePath || typeof message.instance !== "string"
      || !Number.isSafeInteger(message.generation) || (message.generation as number) < 0
      || !Number.isSafeInteger(message.sequence) || (message.sequence as number) < 0) return invalid();
    if (message.type === "snapshot") {
      if (identity) return invalid();
      const snapshot = readSnapshot(message);
      split = snapshot.split;
      identity = { instance: message.instance, generation: message.generation as number };
      sequence = message.sequence as number;
      baseline = snapshot.sessions;
      return { sessions: baseline, recommendationsInvalidated: true };
    }
    if (!identity || message.instance !== identity.instance || message.generation !== identity.generation
      || message.base !== sequence || message.sequence !== sequence + 1) return invalid();
    if (message.type === "recommendations-invalidated") {
      sequence++; return { recommendationsInvalidated: true };
    }
    baseline = applyDelta(message, baseline, split);
    sequence++;
    return { sessions: baseline };
  }, expire(now: number): Result {
    let anyExpired = false;
    for (const row of baseline) {
      if (row.enrichment?.state === "ready" && typeof row.enrichment.checkedAt === "number"
        && Number.isFinite(row.enrichment.checkedAt) && now - row.enrichment.checkedAt >= 5000) {
        anyExpired = true;
        break;
      }
    }
    if (!anyExpired) return {};
    const next = baseline.map(row => {
      if (row.enrichment?.state !== "ready" || typeof row.enrichment.checkedAt !== "number"
        || !Number.isFinite(row.enrichment.checkedAt) || now - row.enrichment.checkedAt < 5000) return row;
      return { ...row, enrichment: { ...row.enrichment, state: "stale" as const } };
    });
    baseline = next;
    return { sessions: baseline };
  }, nextExpiryAt(): number | null {
    let earliest: number | null = null;
    for (const row of baseline) {
      if (row.enrichment?.state === "ready" && typeof row.enrichment.checkedAt === "number"
        && Number.isFinite(row.enrichment.checkedAt)) {
        const deadline = row.enrichment.checkedAt + 5000;
        if (earliest === null || deadline < earliest) earliest = deadline;
      }
    }
    return earliest;
  } };
}

interface Options {
  workspacePath: string;
  /** A SQLite workspace sends rows of running sessions only, to clients that say they know. */
  isPaged?: boolean;
  getBackendUrl(): Promise<string>;
  onSessions(rows: SessionInfo[]): void;
  onHealthy(healthy: boolean): void;
  onRecommendationsInvalidated(): void;
  createSocket?: (url: string) => WebSocket;
  scheduler?: PollScheduler;
}

export function startWorkspaceUpdates(options: Options): { dispose(): void; resync(): void } {
  const scheduler = options.scheduler ?? { set: (fn: () => void, ms: number) => setTimeout(fn, ms), clear: (id: unknown) => clearTimeout(id as ReturnType<typeof setTimeout>) };
  let disposed = false, healthy = false, epoch = 0, attempt = 0;
  let socket: WebSocket | null = null;
  let retry: unknown, heartbeat: unknown, expiry: unknown;
  const setHealthy = (next: boolean) => { if (next !== healthy) { healthy = next; options.onHealthy(next); } };
  options.onHealthy(false);

  function fail(current: number) {
    if (disposed || current !== epoch) return;
    epoch++;
    scheduler.clear(heartbeat);
    scheduler.clear(expiry);
    const old = socket; socket = null;
    if (old) { old.onmessage = null; old.onerror = null; old.onclose = null; old.close(); }
    setHealthy(false);
    const delay = Math.min(30_000, 1000 * 2 ** Math.min(attempt++, 5));
    retry = scheduler.set(() => { void connect(); }, delay * (0.8 + Math.random() * 0.2));
  }
  function armHeartbeat(current: number) {
    scheduler.clear(heartbeat);
    heartbeat = scheduler.set(() => fail(current), 30_000);
  }
  async function connect() {
    const current = ++epoch;
    try {
      const base = await options.getBackendUrl();
      if (disposed || current !== epoch) return;
      const url = new URL("/workspace/updates", base); url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      url.searchParams.set("workspace", options.workspacePath);
      url.searchParams.set("capability", capability);
      url.searchParams.set("snapshot", "status-first");
      if (options.isPaged) url.searchParams.set("sessionReadProtocol", "2");
      const candidate = (options.createSocket ?? openBackendSocket)(url.toString());
      socket = candidate;
      const state = createStreamState(options.workspacePath);
      const armExpiry = () => {
        if (disposed || current !== epoch) return;
        scheduler.clear(expiry);
        expiry = undefined;
        const nextAt = state.nextExpiryAt();
        if (nextAt === null) return;
        const delay = Math.min(2_147_483_647, Math.max(0, nextAt - Date.now()));
        expiry = scheduler.set(() => {
          expiry = undefined;
          if (disposed || current !== epoch) return;
          const result = state.expire(Date.now());
          if (result.sessions) options.onSessions(result.sessions);
          armExpiry();
        }, delay);
      };
      armHeartbeat(current);
      candidate.onmessage = event => {
        if (disposed || current !== epoch) return;
        try {
          const message: unknown = JSON.parse(String(event.data));
          if (record(message).type === "heartbeat") {
            // A heartbeat confirms liveness only after the snapshot establishes a baseline.
            if (healthy) armHeartbeat(current);
            return;
          }
          const result = state.apply(message);
          // Fence an older REST query before publishing the first stream snapshot.
          if (!healthy) { setHealthy(true); attempt = 0; }
          if (result.sessions) {
            options.onSessions(result.sessions);
            armExpiry();
          }
          if (result.recommendationsInvalidated) options.onRecommendationsInvalidated();
          armHeartbeat(current);
        } catch { fail(current); }
      };
      candidate.onerror = () => fail(current);
      candidate.onclose = () => fail(current);
    } catch { fail(current); }
  }
  const focus = () => { if (!disposed && healthy && socket?.readyState === 1) socket.send("refresh"); };
  if (typeof window !== "undefined") window.addEventListener("focus", focus);
  void connect();
  return {
    dispose() {
      if (disposed) return;
      if (typeof window !== "undefined") window.removeEventListener("focus", focus);
      disposed = true; epoch++; scheduler.clear(retry); scheduler.clear(heartbeat); scheduler.clear(expiry);
      if (socket) { socket.onmessage = null; socket.onclose = null; socket.onerror = null; socket.close(); socket = null; }
      setHealthy(false);
    },
    resync() {
      // Explicit REST mutation/refresh invalidates the old delta baseline.
      if (disposed) return;
      scheduler.clear(retry);
      const current = epoch; fail(current);
      scheduler.clear(retry); attempt = 0; void connect();
    },
  };
}
