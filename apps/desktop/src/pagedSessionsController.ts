import { backendFetch } from "./backendAccess.ts";
import {
  negotiatedSessionReadBase, startPagedSessionReads, type PagedSessionReadOptions, type SessionReadEvent,
} from "./pagedSessionReads.ts";
import {
  actionPreconditionFromDetail, actionPreconditionFromSummary, buildHistorySearchParams,
  classifyPagedStorageError, compareDecimal, decodeHistoryPage, decodeSessionDetail,
  DETAIL_BYTES, detailErrorForStatus, formatActionPreconditionToken, HISTORY_BYTES,
  historyErrorForStatus, historyQueryKey, normalizeHistoryQuery, parseSessionReadProtocolRejection,
  readSessionJson, readSessionProtocolRejection, sessionId, sessionReadErrorReason,
  SESSION_READ_PROTOCOL, SESSION_READ_PROTOCOL_HEADER,
  validateHistoryQuery,
  type DetailErrorReason, type HistoryErrorReason, type HistoryPage, type LiveSummary,
  type PagedHistoryQuery, type PagedHistoryQueryInput, type PagedSessionAction,
  type PagedSessionActionPrecondition, type PagedStorageNotice, type SessionDetail,
  type SessionReadProtocolRejection, type SessionSummary,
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
  /** What the sidecar needs to accept the action. Known once the details are loaded. */
  token: string | null;
}

export interface PagedSessionResumeRequest {
  origin: string;
  id: string;
  createdAt?: string;
}

export interface PagedSessionsSnapshot {
  source: "connecting" | SessionReadEvent["source"];
  protocolError?: SessionReadProtocolRejection;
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
    headers: { [SESSION_READ_PROTOCOL_HEADER]: String(SESSION_READ_PROTOCOL) },
  };
}

function detailPath(id: string): string {
  // Escape an unreserved character when the ID also names a literal list route.
  const segment = id === "history" || id === "live" ? `%${id.codePointAt(0)!.toString(16)}${id.slice(1)}` : id;
  return `/sessions/${segment}`;
}

function discard(response: Response): void {
  void response.body?.cancel().catch(() => {});
}

function statusForQueryError(reason: HistoryErrorReason): PagedHistoryStatus {
  return reason === "invalid_history_query" ? "invalid-query" : "unavailable";
}

function initialHistoryStatus(queryError: HistoryErrorReason | null, state: PagedHistoryQuery["state"]): PagedHistoryStatus {
  if (queryError !== null) return statusForQueryError(queryError);
  return state === "active" ? "ready" : "loading";
}

function isPagedErrorStatus(status: number): boolean {
  return status === 400 || status === 413 || status === 503;
}

function matchesDetailIdentity(detail: SessionDetail, target: SelectedIdentity): boolean {
  return detail.document.id === target.id
    && (target.createdAt === undefined || detail.document.createdAt === target.createdAt);
}

interface PreconditionCandidate {
  fromLive: boolean;
  value: PagedSessionActionPrecondition;
}

function findHistoryRow(pages: readonly HistoryPage[], id: string): SessionSummary | undefined {
  for (const page of pages) {
    const match = page.rows.find(row => row.id === id);
    if (match) return match;
  }
  return undefined;
}

function selectBestPrecondition(candidates: readonly PreconditionCandidate[]): PagedSessionActionPrecondition | null {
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

function createPendingResumeEntry(identity: SelectedIdentity): PagedPendingResume & { superseded: boolean } {
  return {
    id: identity.id,
    ...(identity.createdAt !== undefined ? { createdAt: identity.createdAt } : {}),
    superseded: false,
  };
}

function buildResumeRequest(origin: string, identity: SelectedIdentity): PagedSessionResumeRequest {
  return {
    origin,
    id: identity.id,
    ...(identity.createdAt !== undefined ? { createdAt: identity.createdAt } : {}),
  };
}

function buildMutationError(
  id: string,
  createdAt: string | undefined,
  operation: PagedSessionAction | "resume",
  error: unknown,
): PagedMutationError {
  const notice = classifyPagedStorageError(error);
  // An action that was refused says why; only a storage reason has its own words.
  const { status } = error && typeof error === "object" ? error as { status?: unknown } : {};
  const isPlain = error instanceof Error && error.message.trim() !== "" && notice.reasonCode === undefined && status === undefined;
  return {
    id,
    ...(createdAt !== undefined ? { createdAt } : {}),
    operation,
    notice: isPlain ? { ...notice, message: error.message } : notice,
  };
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
  let protocolError: SessionReadProtocolRejection | undefined;
  let live: readonly LiveSummary[] = [];
  let historyStatus: PagedHistoryStatus = initialHistoryStatus(queryError, query.state);
  let historyErrorReason: HistoryErrorReason | undefined = queryError ?? undefined;
  let historyGeneration: string | undefined;
  let historyPages: HistoryPage[] = [];
  let windowCurrent = false;
  let earlier = false;
  let selection: Selection | null = null;
  let historyRequest: { controller: AbortController; polling: boolean } | null = null;
  let detailRequest: AbortController | null = null;
  let subscription: { dispose(): void } | null = null;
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
      source,
      ...(protocolError ? { protocolError } : {}),
      live, query, selection,
      pendingActions: Object.fromEntries(pendingActions),
      pendingResumes: resumesSnapshot,
      lastMutationError,
      history: {
        rows: historyPages.flatMap(page => page.rows.filter(row => !liveIds.has(row.id))),
        status: historyStatus,
        ...(historyErrorReason ? { errorReason: historyErrorReason } : {}),
        generation: historyGeneration,
        hasEarlier: earlier,
        hasMore: source !== "protocol-error" && query.state !== "active" && queryError === null && windowCurrent
          && (historyPages.at(-1)?.hasMore ?? false),
      },
    });
  }

  function retireHistory(): void {
    historyRequest?.controller.abort();
    historyRequest = null;
  }

  function enterProtocolError(error: SessionReadProtocolRejection): void {
    if (disposed) return;
    source = "protocol-error";
    protocolError = error;
    windowCurrent = false;
    historyStatus = "unavailable";
    historyErrorReason = undefined;
    retireHistory();
    detailRequest?.abort();
    detailRequest = null;
    if (selection) {
      selection = {
        id: selection.id,
        ...(selection.createdAt !== undefined ? { createdAt: selection.createdAt } : {}),
        status: "unavailable",
      };
    }
    const retiredSub = subscription;
    subscription = null;
    retiredSub?.dispose();
    publish();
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
    refreshChangedSelection();
  }

  /** The details carry the action token, so they must not outlive a change made elsewhere. */
  function refreshChangedSelection(): void {
    if (selection?.status !== "ready" || pendingActions.has(selection.id) || pendingResumes.has(selection.id)) return;
    const { id, createdAt, detail } = selection;
    const row = live.find(row => row.id === id) ?? findHistoryRow(historyPages, id);
    // One outside the loaded pages stays; a refused action reads it again.
    if (!row || (row.organizationRevision === detail.organization.revision && row.state === detail.organization.state)) return;
    void selectSession({ id, createdAt });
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
    if (status === 400 || cursor === null) windowCurrent = false;
    historyStatus = "unavailable";
    historyErrorReason = reason;
  }

  function isHistoryReadBlocked(): boolean {
    return disposed || source === "protocol-error" || historyRequest !== null || queryError !== null || query.state === "active";
  }

  async function handleHistoryProtocolOrConflict(
    response: Response,
    cursor: string | null,
    signal: AbortSignal,
    current: () => boolean,
  ): Promise<void> {
    const body = await readSessionJson(response, 1024, response.status);
    if (!current()) return;
    signal.throwIfAborted();
    const rejection = parseSessionReadProtocolRejection(response.status, body, response.headers.get("upgrade"));
    if (rejection) {
      enterProtocolError(rejection);
      return;
    }
    const reason = body && typeof body === "object" && !Array.isArray(body)
      ? (body as Record<string, unknown>).reasonCode
      : undefined;
    if (cursor !== null && response.status === 409 && reason === "history_changed") {
      await refreshHistory();
      return;
    }
    throw new Error("History read failed");
  }

  async function handleHistoryErrorStatus(
    response: Response,
    cursor: string | null,
    signal: AbortSignal,
    current: () => boolean,
  ): Promise<void> {
    const reason = historyErrorForStatus(response.status, await sessionReadErrorReason(response));
    if (!current()) return;
    signal.throwIfAborted();
    applyQueryFailure(response.status, reason, cursor);
  }

  async function applyDecodedHistoryPage(page: HistoryPage, cursor: string | null): Promise<void> {
    if (olderGeneration(page.generation)) throw new Error("History generation is stale");
    if (cursor === null) {
      admitHead(page);
      return;
    }
    if (page.generation !== historyGeneration) {
      historyGeneration = page.generation;
      await refreshHistory();
      return;
    }
    appendPage(page, cursor);
  }

  async function readHistory(cursor: string | null, polling = false): Promise<void> {
    if (!polling && historyRequest?.polling) retireHistory();
    if (isHistoryReadBlocked()) return;
    const requestKey = currentQueryKey;
    const controller = new AbortController();
    historyRequest = { controller, polling };
    const current = () => !disposed && historyRequest?.controller === controller && currentQueryKey === requestKey;
    if (!polling || !windowCurrent) {
      historyStatus = "loading";
      historyErrorReason = undefined;
    }
    publish();
    if (!current()) return;
    const url = new URL("/sessions/history", origin);
    url.search = buildHistorySearchParams(query, cursor).toString();
    const init = requestOptions(controller);
    try {
      const response = await fetch(url.href, init);
      if (!current()) { discard(response); return; }
      if (response.status === 426 || response.status === 409) {
        await handleHistoryProtocolOrConflict(response, cursor, init.signal, current);
        return;
      }
      if (isPagedErrorStatus(response.status)) {
        await handleHistoryErrorStatus(response, cursor, init.signal, current);
        return;
      }
      const page = decodeHistoryPage(await readSessionJson(response, HISTORY_BYTES));
      if (!current()) return;
      init.signal.throwIfAborted();
      // An unchanged head must not evict the pages the user has browsed to.
      if (polling && windowCurrent && page.generation === historyGeneration) {
        historyStatus = "ready";
        historyErrorReason = undefined;
        return;
      }
      await applyDecodedHistoryPage(page, cursor);
    } catch {
      if (current()) {
        if (cursor === null) windowCurrent = false;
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
    if (disposed || source === "protocol-error") return Promise.resolve();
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
    if (source === "protocol-error") {
      historyStatus = "unavailable";
      publish();
      return Promise.resolve();
    }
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

  function acceptRest(): boolean {
    if (queryError !== null || historyStatus === "invalid-query") return false;
    if (query.state === "active") {
      historyStatus = "ready";
      historyErrorReason = undefined;
      return false;
    }
    if (historyRequest) return false;
    // readHistory publishes the new live rows before awaiting its own request.
    void readHistory(null, true);
    return true;
  }

  function acceptUnavailable(): void {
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
  }

  function acceptStream(event: Extract<SessionReadEvent, { source: "stream" }>, previous: PagedSessionsSnapshot["source"]): boolean {
    if (event.historyGeneration !== undefined) {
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
        return true;
      }
      return false;
    }
    if (previous !== "stream" && query.state === "active" && queryError === null) {
      historyStatus = "ready";
      historyErrorReason = undefined;
    }
    return false;
  }

  function accept(event: SessionReadEvent): void {
    if (disposed || source === "protocol-error") return;
    if (event.source === "protocol-error") {
      enterProtocolError(event.error);
      return;
    }
    const previous = source;
    source = event.source;
    if (event.source === "unavailable") {
      acceptUnavailable();
    } else {
      if (event.live) live = event.live;
      const handled = event.source === "rest"
        ? acceptRest()
        : acceptStream(event, previous);
      if (handled) return;
    }
    publish();
  }

  async function handleSelectNotFound(
    response: Response,
    signal: AbortSignal,
    target: SelectedIdentity,
    current: () => boolean,
  ): Promise<void> {
    const reason = await sessionReadErrorReason(response);
    if (!current()) return;
    signal.throwIfAborted();
    if (reason !== "session_not_found") throw new Error("Selected session read failed");
    selection = { ...target, status: "not-found" };
  }

  async function handleSelectErrorStatus(
    response: Response,
    signal: AbortSignal,
    target: SelectedIdentity,
    current: () => boolean,
  ): Promise<void> {
    const reason = detailErrorForStatus(response.status, await sessionReadErrorReason(response));
    if (!current()) return;
    signal.throwIfAborted();
    selection = {
      ...target,
      status: "unavailable",
      ...(reason ? { errorReason: reason } : {}),
    };
  }

  async function selectSession(identity: SelectedIdentity | null): Promise<void> {
    if (disposed) return;
    detailRequest?.abort();
    detailRequest = null;
    if (source === "protocol-error") {
      selection = identity ? { ...identity, status: "unavailable" } : null;
      publish();
      return;
    }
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
      if (response.status === 426 || response.status === 409) {
        const rejection = await readSessionProtocolRejection(response);
        if (!current()) return;
        init.signal.throwIfAborted();
        if (rejection) {
          selection = { ...target, status: "unavailable" };
          enterProtocolError(rejection);
          return;
        }
        throw new Error("Selected session read failed");
      }
      if (response.status === 404) {
        await handleSelectNotFound(response, init.signal, target, current);
        return;
      }
      if (isPagedErrorStatus(response.status)) {
        await handleSelectErrorStatus(response, init.signal, target, current);
        return;
      }
      const detail = decodeSessionDetail(await readSessionJson(response, DETAIL_BYTES));
      if (!current()) return;
      init.signal.throwIfAborted();
      if (!matchesDetailIdentity(detail, target)) throw new Error("Selected session identity changed");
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

  function collectPreconditionCandidates(id: string): PreconditionCandidate[] {
    const candidates: PreconditionCandidate[] = [];
    const liveRow = live.find(row => row.id === id);
    if (liveRow) candidates.push({ fromLive: true, value: actionPreconditionFromSummary(liveRow) });
    const historyRow = windowCurrent ? findHistoryRow(historyPages, id) : undefined;
    if (historyRow) candidates.push({ fromLive: false, value: actionPreconditionFromSummary(historyRow) });
    if (selection?.id === id && selection.status === "ready") {
      candidates.push({ fromLive: false, value: actionPreconditionFromDetail(selection.detail) });
    }
    return candidates;
  }

  function getActionPrecondition(id: string): PagedSessionActionPrecondition | null {
    if (disposed || !sessionId(id) || (source !== "stream" && source !== "rest")) return null;
    if (selection?.id === id && selection.status === "not-found") return null;
    return selectBestPrecondition(collectPreconditionCandidates(id));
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

  function clearMatchingMutationError(id: string, createdAt: string | undefined): void {
    if (mutationErrorMatches(id, createdAt)) lastMutationError = null;
  }

  function assertSessionActionAllowed(precondition: PagedSessionActionPrecondition): void {
    if (!options.executeAction) throw new Error("Session actions are not configured.");
    if (!sessionId(precondition.id)) throw new Error("Invalid session action precondition.");
    if (pendingActions.has(precondition.id)) throw new Error("A session action is already running.");
    if (!isActionPreconditionCurrent(precondition)) {
      throw new Error("Session action precondition is stale; refresh and try again.");
    }
  }

  function supersedePendingResume(id: string): void {
    const resume = pendingResumes.get(id);
    if (!resume) return;
    resume.superseded = true;
    pendingResumes.delete(id);
  }

  function removeDeletedSessionRows(id: string, createdAt: string): void {
    live = live.filter(row => !(row.id === id && row.createdAt === createdAt));
    historyPages = historyPages.map(page => ({
      ...page,
      rows: page.rows.filter(row => !(row.id === id && row.createdAt === createdAt)),
    }));
    if (selectionMatches(id, createdAt)) {
      detailRequest?.abort();
      detailRequest = null;
      selection = null;
    }
  }

  async function finalizeDeleteAction(
    precondition: PagedSessionActionPrecondition,
    currentAction: () => boolean,
  ): Promise<boolean> {
    if (!hasReplacementIdentity(precondition.id, precondition.createdAt)) {
      options.onTerminalDispose?.(precondition.id);
      if (!currentAction()) return false;
    }
    removeDeletedSessionRows(precondition.id, precondition.createdAt);
    publish();
    if (!currentAction()) return false;
    await refreshAfterMutation(precondition.id, precondition.createdAt, false);
    return true;
  }

  async function finalizeSessionAction(
    precondition: PagedSessionActionPrecondition,
    action: PagedSessionAction,
    currentAction: () => boolean,
  ): Promise<boolean> {
    if (action === "delete") {
      return finalizeDeleteAction(precondition, currentAction);
    }
    await refreshAfterMutation(precondition.id, precondition.createdAt, true);
    return true;
  }

  function clearPendingAction(id: string, entry: PagedPendingAction): void {
    if (pendingActions.get(id) !== entry) return;
    pendingActions.delete(id);
    if (!disposed) publish();
  }

  function shouldDisposeTerminalAfterFailedDelete(
    precondition: PagedSessionActionPrecondition,
    action: PagedSessionAction,
    hadMatchingSelection: boolean,
  ): boolean {
    return action === "delete" && hadMatchingSelection
      && selectionMatches(precondition.id, precondition.createdAt)
      && selection?.status === "not-found"
      && !hasReplacementIdentity(precondition.id, precondition.createdAt);
  }

  async function handleDispatchedActionError(
    precondition: PagedSessionActionPrecondition,
    action: PagedSessionAction,
    error: unknown,
    currentAction: () => boolean,
  ): Promise<boolean> {
    lastMutationError = buildMutationError(precondition.id, precondition.createdAt, action, error);
    const hadMatchingSelection = selectionMatches(precondition.id, precondition.createdAt);
    await refreshAfterMutation(precondition.id, precondition.createdAt, hadMatchingSelection);
    if (!currentAction()) return false;
    if (shouldDisposeTerminalAfterFailedDelete(precondition, action, hadMatchingSelection)) {
      options.onTerminalDispose?.(precondition.id);
    }
    return true;
  }

  // A context menu must not select the row or reuse another session's action token.
  async function readMenuDetail(target: PagedSessionActionPrecondition, request: AbortController) {
    if (!isActionPreconditionCurrent(target)) return null;
    const init = requestOptions(request);
    const response = await fetch(new URL(detailPath(target.id), origin).href, init);
    if (response.status === 426 || response.status === 409) {
      const rejection = await readSessionProtocolRejection(response);
      if (rejection && !init.signal.aborted && !disposed) enterProtocolError(rejection);
      return null;
    }
    const detail = decodeSessionDetail(await readSessionJson(response, DETAIL_BYTES));
    init.signal.throwIfAborted();
    return isActionPreconditionCurrent(target) && actionPreconditionFromDetail(detail).token === target.token
      && detail.actions.sessionActionToken ? detail : null;
  }

  async function runSessionAction(
    precondition: PagedSessionActionPrecondition,
    action: PagedSessionAction,
    menuDetail?: SessionDetail,
  ): Promise<unknown> {
    if (disposed) return;
    assertSessionActionAllowed(precondition);
    const detail = menuDetail ?? (selection?.id === precondition.id && selection.status === "ready" ? selection.detail : null);
    if (detail && actionPreconditionFromDetail(detail).token !== precondition.token) {
      throw new Error("Session changed. Refresh and try again.");
    }
    const token = detail?.actions.sessionActionToken ?? null;
    supersedePendingResume(precondition.id);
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
      const result = await options.executeAction!({
        origin,
        id: precondition.id,
        createdAt: precondition.createdAt,
        organizationRevision: precondition.organizationRevision,
        state: precondition.state,
        action,
        token,
      });
      if (!currentAction()) return;
      clearMatchingMutationError(precondition.id, precondition.createdAt);
      if (!(await finalizeSessionAction(precondition, action, currentAction))) return;
      return result;
    } catch (error) {
      if (!currentAction()) return;
      if (!dispatched) throw error;
      if (await handleDispatchedActionError(precondition, action, error, currentAction)) throw error;
    } finally {
      clearPendingAction(precondition.id, entry);
    }
  }

  function assertResumeAllowed(identity: SelectedIdentity): boolean {
    if (source === "protocol-error") throw new Error("Session read protocol upgrade or workspace reopen required.");
    if (!options.executeResume) throw new Error("Session resume is not configured.");
    if (!sessionId(identity.id)) throw new Error("Invalid session identity.");
    if (pendingResumes.has(identity.id)) return false;
    if (pendingActions.has(identity.id)) throw new Error("A session action is already running.");
    return true;
  }

  function clearPendingResume(id: string, operation: PagedPendingResume & { superseded: boolean }): void {
    if (pendingResumes.get(id) !== operation) return;
    pendingResumes.delete(id);
    if (!disposed) publish();
  }

  async function runResumeSession(identity: SelectedIdentity): Promise<unknown> {
    if (disposed || !assertResumeAllowed(identity)) return;
    const operation = createPendingResumeEntry(identity);
    pendingResumes.set(identity.id, operation);
    const active = () => !disposed && pendingResumes.get(identity.id) === operation && !operation.superseded;
    let dispatched = false;
    try {
      options.onTerminalDispose?.(identity.id);
      if (!active()) return;
      publish();
      if (!active()) return;
      dispatched = true;
      const result = await options.executeResume!(buildResumeRequest(origin, identity));
      if (!active()) return;
      clearMatchingMutationError(identity.id, identity.createdAt);
      await refreshAfterMutation(identity.id, identity.createdAt, true);
      return result;
    } catch (error) {
      if (!active()) return;
      if (!dispatched) throw error;
      lastMutationError = buildMutationError(identity.id, identity.createdAt, "resume", error);
      await refreshAfterMutation(identity.id, identity.createdAt, true);
      if (active()) throw error;
    } finally {
      clearPendingResume(identity.id, operation);
    }
  }

  function isSubscriptionRetired(): boolean {
    return disposed || source === "protocol-error";
  }

  subscription = startPagedSessionReads({
    ...options,
    onEvent: accept,
    // Poll live rows alone. The controller owns filtered pages and their deadlines.
    historyQuery: () => null,
  });
  if (isSubscriptionRetired()) {
    subscription?.dispose();
    subscription = null;
  }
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
    readMenuDetail,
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
