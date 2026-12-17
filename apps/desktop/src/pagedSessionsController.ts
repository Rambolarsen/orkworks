import { backendFetch } from "./backendAccess.ts";
import {
  negotiatedSessionReadBase, startPagedSessionReads, type PagedSessionReadOptions, type SessionReadEvent,
} from "./pagedSessionReads.ts";
import {
  actionPreconditionFromDetail, actionPreconditionFromSummary, buildHistorySearchParams,
  classifyPagedStorageError, compareDecimal, decodeHistoryPage, decodeSessionDetail,
  DETAIL_BYTES, detailErrorForStatus, formatActionPreconditionToken, HISTORY_BYTES,
  historyErrorForStatus, historyQueryKey, normalizeHistoryQuery, readSessionJson, sessionId,
  sessionReadErrorReason, validateHistoryQuery,
  type DetailErrorReason, type HistoryErrorReason, type HistoryPage, type LiveSummary,
  type PagedHistoryQuery, type PagedHistoryQueryInput, type PagedSessionAction,
  type PagedSessionActionPrecondition, type PagedStorageNotice, type SessionDetail,
  type SessionSummary,
} from "./pagedSessionWire.ts";

const MAX_HISTORY_ROWS = 200;
const READ_TIMEOUT_MS = 10_000;

interface SelectedIdentity {
  id: string;
  createdAt?: string;
}

type Selection =
  | { id: string; createdAt?: string; status: "loading" }
  | { id: string; createdAt?: string; status: "not-found" }
  | { id: string; createdAt?: string; status: "unavailable"; errorReason?: DetailErrorReason }
  | { id: string; createdAt: string; status: "ready"; detail: SessionDetail };

export type PagedHistoryStatus = "loading" | "ready" | "invalid-query" | "unavailable";

export interface PagedPendingAction {
  id: string;
  createdAt: string;
  action: PagedSessionAction;
  token: string;
}

export interface PagedPendingResume {
  id: string;
  createdAt?: string;
}

export interface PagedMutationError {
  id: string;
  createdAt?: string;
  operation: PagedSessionAction | "resume";
  notice: PagedStorageNotice;
}

export interface PagedSessionActionRequest {
  origin: string;
  id: string;
  createdAt: string;
  organizationRevision: string;
  state: SessionSummary["state"];
  action: PagedSessionAction;
  token: string;
}

export interface PagedSessionResumeRequest {
  origin: string;
  id: string;
  createdAt?: string;
}

export interface PagedSessionsSnapshot {
  source: "connecting" | SessionReadEvent["source"];
  live: readonly LiveSummary[];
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
  pendingActions: Readonly<Record<string, PagedPendingAction>>;
  pendingResumes: Readonly<Record<string, PagedPendingResume>>;
  lastMutationError: PagedMutationError | null;
}

type Options = Omit<PagedSessionReadOptions, "onEvent" | "historyQuery"> & {
  initialQuery?: PagedHistoryQueryInput;
  executeAction?: (request: PagedSessionActionRequest) => Promise<unknown>;
  executeResume?: (request: PagedSessionResumeRequest) => Promise<unknown>;
  onTerminalDispose?: (id: string) => void;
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
  const pendingActions = new Map<string, PagedPendingAction>();
  const pendingResumes = new Map<string, PagedPendingResume & { superseded: boolean }>();
  let lastMutationError: PagedMutationError | null = null;
  let disposed = false;

  function publish(): void {
    if (disposed) return;
    const liveIds = new Set(live.map(row => row.id));
    const resumesSnapshot = Object.fromEntries(
      [...pendingResumes].map(([id, entry]): [string, PagedPendingResume] => [
        id,
        entry.createdAt !== undefined
          ? { id: entry.id, createdAt: entry.createdAt }
          : { id: entry.id },
      ]),
    );
    options.onChange({
      source, live, query, selection,
      pendingActions: Object.fromEntries(pendingActions),
      pendingResumes: resumesSnapshot,
      lastMutationError,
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
      if (response.status === 400 || response.status === 413 || response.status === 503) {
        const reason = detailErrorForStatus(response.status, await sessionReadErrorReason(response));
        if (!current()) return;
        init.signal.throwIfAborted();
        selection = {
          ...target,
          status: "unavailable",
          ...(reason ? { errorReason: reason } : {}),
        };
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

  function getActionPrecondition(id: string): PagedSessionActionPrecondition | null {
    if (disposed || !sessionId(id) || (source !== "stream" && source !== "rest")) return null;
    if (selection?.id === id && selection.status === "not-found") return null;
    const candidates: Array<{ fromLive: boolean; value: PagedSessionActionPrecondition }> = [];
    const liveRow = live.find(row => row.id === id);
    if (liveRow) candidates.push({ fromLive: true, value: actionPreconditionFromSummary(liveRow) });
    if (windowCurrent) {
      for (const page of historyPages) {
        const match = page.rows.find(row => row.id === id);
        if (match) {
          candidates.push({ fromLive: false, value: actionPreconditionFromSummary(match) });
          break;
        }
      }
    }
    if (selection?.id === id && selection.status === "ready") {
      candidates.push({ fromLive: false, value: actionPreconditionFromDetail(selection.detail) });
    }
    if (!candidates.length) return null;
    let best = candidates[0];
    for (let i = 1; i < candidates.length; i++) {
      const next = candidates[i];
      if (next.value.createdAt !== best.value.createdAt) return null;
      const cmp = compareDecimal(next.value.organizationRevision, best.value.organizationRevision);
      if (cmp > 0) {
        best = next;
      } else if (cmp === 0 && next.value.state !== best.value.state && !best.fromLive) {
        return null;
      }
    }
    return best.value;
  }

  function selectionMatches(id: string, createdAt: string | undefined): boolean {
    return selection?.id === id
      && (createdAt === undefined || selection.createdAt === undefined || selection.createdAt === createdAt);
  }

  function mutationErrorMatches(id: string, createdAt: string | undefined): boolean {
    return lastMutationError !== null
      && lastMutationError.id === id
      && (createdAt === undefined
        || lastMutationError.createdAt === undefined
        || lastMutationError.createdAt === createdAt);
  }

  function hasReplacementIdentity(id: string, createdAt: string): boolean {
    return live.some(row => row.id === id && row.createdAt !== createdAt)
      || historyPages.some(page => page.rows.some(row => row.id === id && row.createdAt !== createdAt))
      || (selection?.id === id && selection.createdAt !== undefined && selection.createdAt !== createdAt);
  }

  function isActionPreconditionCurrent(precondition: PagedSessionActionPrecondition): boolean {
    if (!sessionId(precondition.id) || precondition.token !== formatActionPreconditionToken(precondition)) {
      return false;
    }
    const current = getActionPrecondition(precondition.id);
    return current !== null && current.token === precondition.token;
  }

  async function refreshAfterMutation(
    id: string,
    createdAt: string | undefined,
    refreshSelection: boolean,
  ): Promise<void> {
    if (disposed) return;
    const tasks: Promise<void>[] = [];
    if (query.state !== "active" && queryError === null && (source === "stream" || source === "rest")) {
      tasks.push(refreshHistory());
    }
    if (refreshSelection && selectionMatches(id, createdAt)) {
      tasks.push(selectSession({ id, ...(createdAt !== undefined ? { createdAt } : {}) }));
    }
    await Promise.all(tasks);
  }

  async function runSessionAction(
    precondition: PagedSessionActionPrecondition,
    action: PagedSessionAction,
  ): Promise<unknown> {
    if (disposed) return;
    if (!options.executeAction) throw new Error("Session actions are not configured.");
    if (!sessionId(precondition.id)) throw new Error("Invalid session action precondition.");
    if (pendingActions.has(precondition.id)) throw new Error("A session action is already running.");
    if (!isActionPreconditionCurrent(precondition)) {
      throw new Error("Session action precondition is stale; refresh and try again.");
    }
    const resume = pendingResumes.get(precondition.id);
    if (resume) {
      resume.superseded = true;
      pendingResumes.delete(precondition.id);
    }
    const entry: PagedPendingAction = {
      id: precondition.id,
      createdAt: precondition.createdAt,
      action,
      token: precondition.token,
    };
    pendingActions.set(precondition.id, entry);
    const currentAction = () => !disposed && pendingActions.get(precondition.id) === entry;
    let dispatched = false;
    try {
      publish();
      if (!currentAction()) return;
      dispatched = true;
      const result = await options.executeAction({
        origin,
        id: precondition.id,
        createdAt: precondition.createdAt,
        organizationRevision: precondition.organizationRevision,
        state: precondition.state,
        action,
        token: precondition.token,
      });
      if (!currentAction()) return;
      if (mutationErrorMatches(precondition.id, precondition.createdAt)) lastMutationError = null;
      if (action === "delete") {
        if (!hasReplacementIdentity(precondition.id, precondition.createdAt)) {
          options.onTerminalDispose?.(precondition.id);
          if (!currentAction()) return;
        }
        live = live.filter(row => !(row.id === precondition.id && row.createdAt === precondition.createdAt));
        historyPages = historyPages.map(page => ({
          ...page,
          rows: page.rows.filter(row => !(row.id === precondition.id && row.createdAt === precondition.createdAt)),
        }));
        if (selectionMatches(precondition.id, precondition.createdAt)) {
          detailRequest?.abort();
          detailRequest = null;
          selection = null;
        }
        publish();
        if (!currentAction()) return;
        await refreshAfterMutation(precondition.id, precondition.createdAt, false);
      } else {
        await refreshAfterMutation(precondition.id, precondition.createdAt, true);
      }
      return result;
    } catch (error) {
      if (!currentAction()) return;
      if (!dispatched) throw error;
      lastMutationError = {
        id: precondition.id,
        createdAt: precondition.createdAt,
        operation: action,
        notice: classifyPagedStorageError(error),
      };
      const hadMatchingSelection = selectionMatches(precondition.id, precondition.createdAt);
      await refreshAfterMutation(precondition.id, precondition.createdAt, hadMatchingSelection);
      if (!currentAction()) return;
      if (action === "delete" && hadMatchingSelection && selectionMatches(precondition.id, precondition.createdAt)
        && selection?.status === "not-found" && !hasReplacementIdentity(precondition.id, precondition.createdAt)) {
        options.onTerminalDispose?.(precondition.id);
      }
      throw error;
    } finally {
      if (pendingActions.get(precondition.id) === entry) {
        pendingActions.delete(precondition.id);
        if (!disposed) publish();
      }
    }
  }

  async function runResumeSession(identity: SelectedIdentity): Promise<unknown> {
    if (disposed) return;
    if (!options.executeResume) throw new Error("Session resume is not configured.");
    if (!sessionId(identity.id)) throw new Error("Invalid session identity.");
    if (pendingResumes.has(identity.id)) return;
    if (pendingActions.has(identity.id)) throw new Error("A session action is already running.");
    const operation: PagedPendingResume & { superseded: boolean } = {
      id: identity.id,
      ...(identity.createdAt !== undefined ? { createdAt: identity.createdAt } : {}),
      superseded: false,
    };
    pendingResumes.set(identity.id, operation);
    const active = () => !disposed && pendingResumes.get(identity.id) === operation && !operation.superseded;
    let dispatched = false;
    try {
      options.onTerminalDispose?.(identity.id);
      if (!active()) return;
      publish();
      if (!active()) return;
      dispatched = true;
      const result = await options.executeResume({
        origin,
        id: identity.id,
        ...(identity.createdAt !== undefined ? { createdAt: identity.createdAt } : {}),
      });
      if (!active()) return;
      if (mutationErrorMatches(identity.id, identity.createdAt)) lastMutationError = null;
      await refreshAfterMutation(identity.id, identity.createdAt, true);
      return result;
    } catch (error) {
      if (!active()) return;
      if (!dispatched) throw error;
      lastMutationError = {
        id: identity.id,
        ...(identity.createdAt !== undefined ? { createdAt: identity.createdAt } : {}),
        operation: "resume",
        notice: classifyPagedStorageError(error),
      };
      await refreshAfterMutation(identity.id, identity.createdAt, true);
      if (!active()) return;
      throw error;
    } finally {
      if (pendingResumes.get(identity.id) === operation) {
        pendingResumes.delete(identity.id);
        if (!disposed) publish();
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
    getActionPrecondition,
    isActionPreconditionCurrent,
    runSessionAction,
    runResumeSession,
    clearMutationError() {
      if (disposed || lastMutationError === null) return;
      lastMutationError = null;
      publish();
    },
    dispose() {
      disposed = true;
      for (const resume of pendingResumes.values()) resume.superseded = true;
      pendingActions.clear();
      pendingResumes.clear();
      lastMutationError = null;
      subscription?.dispose();
      retireHistory();
      detailRequest?.abort();
      detailRequest = null;
    },
  };
}
