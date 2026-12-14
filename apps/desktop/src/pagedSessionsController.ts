import { backendFetch } from "./backendAccess.ts";
import {
  negotiatedSessionReadBase, startPagedSessionReads, type PagedSessionReadOptions, type SessionReadEvent,
} from "./pagedSessionReads.ts";
import {
  compareDecimal, decodeHistoryPage, decodeSessionDetail, DETAIL_BYTES, HISTORY_BYTES, HISTORY_LIMIT,
  readSessionJson, sessionId, sessionReadErrorReason, type HistoryPage, type LiveSummary, type SessionDetail, type SessionSummary,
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

export interface PagedSessionsSnapshot {
  source: "connecting" | SessionReadEvent["source"];
  live: readonly LiveSummary[];
  history: {
    rows: readonly SessionSummary[];
    status: "loading" | "ready" | "unavailable";
    generation?: string;
    hasEarlier: boolean;
    hasMore: boolean;
  };
  selection: Selection | null;
}

type Options = Omit<PagedSessionReadOptions, "onEvent"> & {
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

/** Read-only state for one negotiated workspace opening. Dispose before replacing it. */
export function createPagedSessionsController(options: Options) {
  const base = negotiatedSessionReadBase(options.binding);
  if (!base) return null;
  const origin = base.origin;
  const fetch = options.fetch ?? backendFetch;
  const historyUrl = new URL("/sessions/history", origin);
  historyUrl.searchParams.set("limit", String(HISTORY_LIMIT));

  let source: PagedSessionsSnapshot["source"] = "connecting";
  let live: readonly LiveSummary[] = [];
  let historyStatus: PagedSessionsSnapshot["history"]["status"] = "loading";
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
    options.onChange({
      source, live, selection,
      history: {
        rows: historyPages.flatMap(page => page.rows.filter(row => !liveIds.has(row.id))),
        status: historyStatus, generation: historyGeneration, hasEarlier: earlier,
        hasMore: windowCurrent && (historyPages.at(-1)?.hasMore ?? false),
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
  }

  async function readHistory(cursor: string | null): Promise<void> {
    if (disposed || historyRequest) return;
    const controller = new AbortController();
    historyRequest = controller;
    const current = () => !disposed && historyRequest === controller;
    historyStatus = "loading";
    publish();
    if (!current()) return;
    const url = new URL(historyUrl);
    if (cursor !== null) url.searchParams.set("cursor", cursor);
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
      if (current()) historyStatus = "unavailable";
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
    return readHistory(null);
  }

  function accept(event: SessionReadEvent): void {
    if (disposed) return;
    const previous = source;
    source = event.source;
    if (event.source === "unavailable") {
      retireHistory();
      // The displayed rows can remain visible, but their cursor is retired.
      windowCurrent = false;
      historyStatus = "unavailable";
    } else {
      if (event.live) live = event.live;
      if (event.source === "rest") {
        if (!olderGeneration(event.history.generation)
          && (previous !== "rest" || historyGeneration !== event.history.generation || !windowCurrent)) {
          retireHistory();
          admitHead(event.history);
        }
      } else if (event.historyGeneration !== undefined) {
        const advanced = historyGeneration !== event.historyGeneration && !olderGeneration(event.historyGeneration);
        if (advanced) historyGeneration = event.historyGeneration;
        if (advanced || previous !== "stream") {
          void refreshHistory();
          return;
        }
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

  const subscription = startPagedSessionReads({ ...options, onEvent: accept });
  publish();

  return {
    refreshHistory,
    loadOlder() {
      const cursor = windowCurrent ? historyPages.at(-1)?.cursor : null;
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
