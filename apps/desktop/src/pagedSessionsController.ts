import { backendFetch } from "./backendAccess.ts";
import {
  negotiatedSessionReadBase, startPagedSessionReads, type PagedSessionReadOptions, type SessionReadEvent,
} from "./pagedSessionReads.ts";
import {
  buildHistorySearchParams, compareDecimal, decodeHistoryPage, decodeSessionDetail, DETAIL_BYTES,
  filterLiveSummaries, HISTORY_BYTES, historyErrorForStatus, historyQueryKey, normalizeHistoryQuery,
  readSessionJson, sessionId, sessionReadErrorReason, validateHistoryQuery,
  type HistoryErrorReason, type HistoryPage, type LiveSummary, type PagedHistoryQuery,
  type PagedHistoryQueryInput, type SessionDetail, type SessionSummary,
} from "./pagedSessionWire.ts";

const MAX_HISTORY_ROWS = 200;
const READ_TIMEOUT_MS = 10_000;

interface SelectedIdentity {
  id: string;
  createdAt?: string;
}

type Selection = SelectedIdentity & (
  | { status: "loading" | "not-found" | "unavailable" }
  | { status: "ready"; createdAt: string; detail: SessionDetail }
);

export type PagedHistoryStatus = "loading" | "ready" | "invalid-query" | "unavailable";

export interface PagedSessionsSnapshot {
  source: "connecting" | SessionReadEvent["source"];
  live: readonly LiveSummary[];
  visibleLive: readonly LiveSummary[];
  query: PagedHistoryQuery;
  history: {
    rows: readonly SessionSummary[];
    status: PagedHistoryStatus;
    errorReason?: HistoryErrorReason;
    generation?: string;
    hasEarlier: boolean;
    hasMore: boolean;
  };
  selection: Selection | null;
}

type Options = Omit<PagedSessionReadOptions, "onEvent" | "historyQuery"> & {
  initialQuery?: PagedHistoryQueryInput;
  onChange(snapshot: PagedSessionsSnapshot): void;
};

function requestOptions(controller: AbortController): RequestInit & { signal: AbortSignal } {
  return {
    signal: AbortSignal.any([controller.signal, AbortSignal.timeout(READ_TIMEOUT_MS)]),
    redirect: "error",
  };
}

function detailPath(id: string): string {
  // Escape an unreserved character when the ID also names a literal list route.
  const segment = id === "history" || id === "live" ? `%${id.charCodeAt(0).toString(16)}${id.slice(1)}` : id;
  return `/sessions/${segment}`;
}

function discard(response: Response): void {
  void response.body?.cancel().catch(() => {});
}

function statusForQueryError(reason: HistoryErrorReason): PagedHistoryStatus {
  return reason === "invalid_history_query" ? "invalid-query" : "unavailable";
}

/** Read-only state for one negotiated workspace opening. Dispose before replacing it. */
export function createPagedSessionsController(options: Options) {
  const base = negotiatedSessionReadBase(options.binding);
  if (!base) return null;
  const origin = base.origin;
  const fetch = options.fetch ?? backendFetch;

  let query = normalizeHistoryQuery(options.initialQuery);
  let currentQueryKey = historyQueryKey(query);
  let queryError = validateHistoryQuery(query);
  let source: PagedSessionsSnapshot["source"] = "connecting";
  let live: readonly LiveSummary[] = [];
  let historyStatus: PagedHistoryStatus = queryError !== null
    ? statusForQueryError(queryError)
    : query.state === "active"
      ? "ready"
      : "loading";
  let historyErrorReason: HistoryErrorReason | undefined = queryError ?? undefined;
  let historyGeneration: string | undefined;
  let historyPages: HistoryPage[] = [];
  let windowCurrent = false;
  let earlier = false;
  let selection: Selection | null = null;
  let historyRequest: AbortController | null = null;
  let detailRequest: AbortController | null = null;
  let disposed = false;

  function publish(): void {
    if (disposed) return;
    const liveIds = new Set(live.map(row => row.id));
    const visibleLive = historyStatus === "invalid-query" ? [] : filterLiveSummaries(live, query);
    options.onChange({
      source, live, visibleLive, query, selection,
      history: {
        rows: historyPages.flatMap(page => page.rows.filter(row => !liveIds.has(row.id))),
        status: historyStatus,
        ...(historyErrorReason ? { errorReason: historyErrorReason } : {}),
        generation: historyGeneration,
        hasEarlier: earlier,
        hasMore: query.state !== "active" && queryError === null && windowCurrent
          && (historyPages.at(-1)?.hasMore ?? false),
      },
    });
  }

  function retireHistory(): void {
    historyRequest?.abort();
    historyRequest = null;
  }

  function olderGeneration(generation: string): boolean {
    return historyGeneration !== undefined && compareDecimal(generation, historyGeneration) < 0;
  }

  function admitHead(page: HistoryPage): void {
    historyPages = [page];
    windowCurrent = true;
    historyGeneration = page.generation;
    earlier = false;
    historyStatus = "ready";
    historyErrorReason = undefined;
  }

  function appendPage(page: HistoryPage, cursor: string): void {
    const retained = new Set(historyPages.flatMap(old => old.rows.map(row => row.id)));
    if (page.cursor === cursor || page.rows.some(row => retained.has(row.id))) {
      throw new Error("History page overlaps the loaded window");
    }
    historyPages.push(page);
    let count = historyPages.reduce((total, loaded) => total + loaded.rows.length, 0);
    while (count > MAX_HISTORY_ROWS) {
      count -= historyPages.shift()!.rows.length;
      earlier = true;
    }
    historyStatus = "ready";
    historyErrorReason = undefined;
  }

  function applyQueryFailure(status: number, reason: HistoryErrorReason | undefined, cursor: string | null): void {
    if (cursor === null && reason === "invalid_history_query") {
      historyPages = [];
      windowCurrent = false;
      earlier = false;
      historyStatus = "invalid-query";
      historyErrorReason = reason;
      return;
    }
    if (status === 400) windowCurrent = false;
    historyStatus = "unavailable";
    historyErrorReason = reason;
  }

  async function readHistory(cursor: string | null): Promise<void> {
    if (disposed || historyRequest || queryError !== null || query.state === "active") return;
    const requestKey = currentQueryKey;
    const controller = new AbortController();
    historyRequest = controller;
    const current = () => !disposed && historyRequest === controller && currentQueryKey === requestKey;
    historyStatus = "loading";
    historyErrorReason = undefined;
    publish();
    if (!current()) return;
    const url = new URL("/sessions/history", origin);
    url.search = buildHistorySearchParams(query, cursor).toString();
    const init = requestOptions(controller);
    try {
      const response = await fetch(url.href, init);
      if (!current()) { discard(response); return; }
      if (cursor !== null && response.status === 409) {
        const reason = await sessionReadErrorReason(response);
        if (!current()) return;
        init.signal.throwIfAborted();
        if (reason !== "history_changed") throw new Error("History read failed");
        await refreshHistory();
        return;
      }
      if (response.status === 400 || response.status === 413 || response.status === 503) {
        const reason = historyErrorForStatus(response.status, await sessionReadErrorReason(response));
        if (!current()) return;
        init.signal.throwIfAborted();
        applyQueryFailure(response.status, reason, cursor);
        return;
      }
      const page = decodeHistoryPage(await readSessionJson(response, HISTORY_BYTES));
      if (!current()) return;
      init.signal.throwIfAborted();
      if (olderGeneration(page.generation)) throw new Error("History generation is stale");
      if (cursor === null) admitHead(page);
      else if (page.generation !== historyGeneration) {
        historyGeneration = page.generation;
        await refreshHistory();
      } else {
        appendPage(page, cursor);
      }
    } catch {
      if (current()) {
        historyStatus = "unavailable";
        historyErrorReason = undefined;
      }
    } finally {
      if (current()) {
        historyRequest = null;
        publish();
      }
    }
  }

  function refreshHistory(): Promise<void> {
    if (disposed) return Promise.resolve();
    retireHistory();
    historyPages = [];
    windowCurrent = false;
    earlier = false;
    if (queryError !== null) {
      historyStatus = statusForQueryError(queryError);
      historyErrorReason = queryError;
      publish();
      return Promise.resolve();
    }
    if (query.state === "active") {
      historyErrorReason = undefined;
      historyStatus = source === "unavailable" ? "unavailable" : "ready";
      publish();
      return Promise.resolve();
    }
    return readHistory(null);
  }

  function setQuery(next: PagedHistoryQueryInput): Promise<void> {
    if (disposed) return Promise.resolve();
    const normalized = normalizeHistoryQuery(next);
    const nextKey = historyQueryKey(normalized);
    if (nextKey === currentQueryKey && (queryError !== null || historyStatus !== "unavailable")) return Promise.resolve();
    retireHistory();
    query = normalized;
    currentQueryKey = nextKey;
    queryError = validateHistoryQuery(normalized);
    historyPages = [];
    windowCurrent = false;
    earlier = false;
    if (queryError !== null) {
      historyStatus = statusForQueryError(queryError);
      historyErrorReason = queryError;
      publish();
      return Promise.resolve();
    }
    historyErrorReason = undefined;
    if (query.state === "active") {
      historyStatus = source === "unavailable" ? "unavailable" : "ready";
      publish();
      return Promise.resolve();
    }
    if (source === "connecting") {
      historyStatus = "loading";
      publish();
      return Promise.resolve();
    }
    if (source === "unavailable") {
      historyStatus = "unavailable";
      publish();
      return Promise.resolve();
    }
    return readHistory(null);
  }

  function acceptRest(event: Extract<SessionReadEvent, { source: "rest" }>, previous: PagedSessionsSnapshot["source"]): boolean {
    if (queryError !== null) {
      historyStatus = statusForQueryError(queryError);
      historyErrorReason = queryError;
      return false;
    }
    if (query.state === "active") {
      historyStatus = "ready";
      historyErrorReason = undefined;
      return false;
    }
    if (event.historyQueryKey !== undefined && event.historyQueryKey !== currentQueryKey) {
      if (!windowCurrent && !historyRequest && historyStatus !== "invalid-query") {
        void readHistory(null);
        return true;
      }
      return false;
    }
    if (event.historyError !== undefined) {
      retireHistory();
      windowCurrent = false;
      historyErrorReason = event.historyError;
      if (event.historyError === "invalid_history_query") {
        historyPages = [];
        earlier = false;
        historyStatus = "invalid-query";
      } else {
        historyStatus = "unavailable";
      }
      return false;
    }
    if (event.history !== undefined) {
      if (!olderGeneration(event.history.generation)
        && (previous !== "rest" || historyGeneration !== event.history.generation || !windowCurrent)) {
        retireHistory();
        admitHead(event.history);
      }
      return false;
    }
    if (!windowCurrent && !historyRequest && historyStatus !== "invalid-query") {
      void readHistory(null);
      return true;
    }
    return false;
  }

  function accept(event: SessionReadEvent): void {
    if (disposed) return;
    const previous = source;
    source = event.source;
    if (event.source === "unavailable") {
      retireHistory();
      // The displayed rows can remain visible, but their cursor is retired.
      windowCurrent = false;
      if (queryError !== null) {
        historyStatus = statusForQueryError(queryError);
        historyErrorReason = queryError;
      } else {
        historyStatus = "unavailable";
        historyErrorReason = undefined;
      }
    } else {
      if (event.live) live = event.live;
      if (event.source === "rest") {
        if (acceptRest(event, previous)) return;
      } else if (event.historyGeneration !== undefined) {
        const advanced = historyGeneration !== event.historyGeneration && !olderGeneration(event.historyGeneration);
        if (advanced) historyGeneration = event.historyGeneration;
        if (queryError !== null) {
          historyStatus = statusForQueryError(queryError);
          historyErrorReason = queryError;
        } else if (query.state === "active") {
          historyStatus = "ready";
          historyErrorReason = undefined;
        } else if (advanced || previous !== "stream") {
          void refreshHistory();
          return;
        }
      } else if (previous !== "stream" && query.state === "active" && queryError === null) {
        historyStatus = "ready";
        historyErrorReason = undefined;
      }
    }
    publish();
  }

  async function selectSession(identity: SelectedIdentity | null): Promise<void> {
    if (disposed) return;
    detailRequest?.abort();
    detailRequest = null;
    if (!identity || !sessionId(identity.id)) {
      selection = identity ? { ...identity, status: "unavailable" } : null;
      publish();
      return;
    }
    const target = { ...identity };
    const controller = new AbortController();
    detailRequest = controller;
    const current = () => !disposed && detailRequest === controller;
    selection = { ...target, status: "loading" };
    publish();
    if (!current()) return;
    const init = requestOptions(controller);
    try {
      const url = new URL(detailPath(target.id), origin);
      const response = await fetch(url.href, init);
      if (!current()) { discard(response); return; }
      if (response.status === 404) {
        const reason = await sessionReadErrorReason(response);
        if (!current()) return;
        init.signal.throwIfAborted();
        if (reason !== "session_not_found") throw new Error("Selected session read failed");
        selection = { ...target, status: "not-found" };
        return;
      }
      const detail = decodeSessionDetail(await readSessionJson(response, DETAIL_BYTES));
      if (!current()) return;
      init.signal.throwIfAborted();
      if (detail.document.id !== target.id || (target.createdAt !== undefined && detail.document.createdAt !== target.createdAt)) {
        throw new Error("Selected session identity changed");
      }
      selection = { id: target.id, createdAt: detail.document.createdAt, status: "ready", detail };
    } catch {
      if (current()) selection = { ...target, status: "unavailable" };
    } finally {
      if (current()) {
        detailRequest = null;
        publish();
      }
    }
  }

  const subscription = startPagedSessionReads({
    ...options,
    onEvent: accept,
    historyQuery() {
      if (queryError !== null || query.state === "active" || historyStatus === "invalid-query") return null;
      return { key: currentQueryKey, params: buildHistorySearchParams(query) };
    },
  });
  publish();

  return {
    setQuery,
    refreshHistory,
    loadOlder() {
      if (queryError !== null || query.state === "active" || !windowCurrent) return Promise.resolve();
      const cursor = historyPages.at(-1)?.cursor;
      return cursor == null ? Promise.resolve() : readHistory(cursor);
    },
    selectSession,
    dispose() {
      disposed = true;
      subscription?.dispose();
      retireHistory();
      detailRequest?.abort();
      detailRequest = null;
    },
  };
}
