import { backendFetch, openBackendSocket } from "./backendAccess.ts";
import {
  createPagedSessionStream, decodeHistoryPage, decodeLiveResponse, HISTORY_BYTES, HISTORY_LIMIT,
  historyErrorForStatus, LIVE_BYTES, readSessionJson, readSessionProtocolRejection,
  SESSION_READ_PROTOCOL, SESSION_READ_PROTOCOL_HEADER, sessionReadErrorReason,
  type HistoryErrorReason, type HistoryPage, type LiveSummary, type SessionReadProtocolRejection,
} from "./pagedSessionWire.ts";
import { browserScheduler, startAbortablePolling, type AbortablePoller, type PollScheduler } from "./sessionPolling.ts";

export interface PagedSessionFallbackHistoryQuery {
  key: string;
  params: URLSearchParams;
}

export type SessionReadEvent =
  | { source: "stream"; live?: readonly LiveSummary[]; historyGeneration?: string }
  | {
    source: "rest";
    live: readonly LiveSummary[];
    history?: HistoryPage;
    historyError?: HistoryErrorReason;
    historyQueryKey?: string;
  }
  | { source: "unavailable" }
  | { source: "protocol-error"; error: SessionReadProtocolRejection };

export interface SessionReadBinding {
  backendUrl: string;
  workspaceIdentity: string;
  sessionReadProtocol?: unknown;
}

export interface PagedSessionReadOptions {
  binding: SessionReadBinding;
  onEvent(event: SessionReadEvent): void;
  historyQuery?: () => PagedSessionFallbackHistoryQuery | null;
  createSocket?: (url: string) => WebSocket;
  fetch?: typeof backendFetch;
  scheduler?: PollScheduler;
}

export function negotiatedSessionReadBase(binding: SessionReadBinding): URL | null {
  const { backendUrl, workspaceIdentity, sessionReadProtocol } = binding;
  if (sessionReadProtocol !== SESSION_READ_PROTOCOL || !workspaceIdentity) return null;
  const base = URL.parse(backendUrl);
  if (!base || base.username || base.password
    || (base.protocol !== "http:" && base.protocol !== "https:")
    || !["127.0.0.1", "localhost", "[::1]"].includes(base.hostname)) return null;
  return base;
}

/** One renderer subscription to a negotiated workspace opening.
 * The caller disposes it before switching or reopening the workspace.
 */
export function startPagedSessionReads(options: PagedSessionReadOptions): { dispose(): void } | null {
  const base = negotiatedSessionReadBase(options.binding);
  if (!base) return null;

  const socketUrl = new URL("/workspace/updates", base);
  socketUrl.protocol = base.protocol === "https:" ? "wss:" : "ws:";
  socketUrl.searchParams.set("workspace", options.binding.workspaceIdentity);
  socketUrl.searchParams.set("sessionReadProtocol", String(SESSION_READ_PROTOCOL));
  const liveUrl = new URL("/sessions/live", base).href;
  const historyUrl = new URL("/sessions/history", base);
  historyUrl.searchParams.set("limit", String(HISTORY_LIMIT));
  const request = options.fetch ?? backendFetch;
  const openSocket = options.createSocket ?? openBackendSocket;
  const scheduler = options.scheduler ?? browserScheduler;

  let disposed = false, failures = 0;
  let socket: WebSocket | null = null;
  let fallback: AbortablePoller | null = null;
  let retry: unknown, handshake: unknown;

  function stopFallback(): void {
    const retired = fallback;
    fallback = null;
    retired?.stop();
  }

  function retireSocket(): void {
    scheduler.clear(handshake);
    handshake = undefined;
    const retired = socket;
    socket = null;
    if (retired) {
      retired.onmessage = retired.onerror = retired.onclose = null;
      retired.close();
    }
  }

  function terminateProtocolError(error: SessionReadProtocolRejection): void {
    if (disposed) return;
    disposed = true;
    scheduler.clear(retry);
    retry = undefined;
    stopFallback();
    retireSocket();
    options.onEvent({ source: "protocol-error", error });
  }

  async function readFallback(signal: AbortSignal): Promise<void> {
    const init = {
      signal,
      redirect: "error" as const,
      headers: { [SESSION_READ_PROTOCOL_HEADER]: String(SESSION_READ_PROTOCOL) },
    };
    function onAbort(): void {
      // Retirement clears fallback before stopping it. An active abort is the poll deadline.
      if (!disposed && fallback) options.onEvent({ source: "unavailable" });
    }
    signal.addEventListener("abort", onAbort, { once: true });
    try {
      const liveResponse = await request(liveUrl, init);
      if (disposed || signal.aborted) {
        void liveResponse.body?.cancel().catch(() => {});
        return;
      }
      if (liveResponse.status === 426 || liveResponse.status === 409) {
        const rejection = await readSessionProtocolRejection(liveResponse);
        if (disposed || signal.aborted) return;
        if (rejection) {
          terminateProtocolError(rejection);
          return;
        }
        options.onEvent({ source: "unavailable" });
        return;
      }
      const live = decodeLiveResponse(await readSessionJson(liveResponse, LIVE_BYTES));
      if (disposed || signal.aborted) return;
      if (!options.historyQuery) {
        const historyResponse = await request(historyUrl.href, init);
        if (disposed || signal.aborted) {
          void historyResponse.body?.cancel().catch(() => {});
          return;
        }
        if (historyResponse.status === 426 || historyResponse.status === 409) {
          const rejection = await readSessionProtocolRejection(historyResponse);
          if (disposed || signal.aborted) return;
          if (rejection) {
            terminateProtocolError(rejection);
            return;
          }
          options.onEvent({ source: "unavailable" });
          return;
        }
        const history = decodeHistoryPage(await readSessionJson(historyResponse, HISTORY_BYTES));
        if (!disposed && !signal.aborted) options.onEvent({ source: "rest", live, history });
        return;
      }
      const query = options.historyQuery();
      if (query === null) {
        if (!disposed && !signal.aborted) options.onEvent({ source: "rest", live });
        return;
      }
      const filteredUrl = new URL("/sessions/history", historyUrl);
      filteredUrl.search = query.params.toString();
      const response = await request(filteredUrl.href, init);
      if (disposed || signal.aborted) {
        void response.body?.cancel().catch(() => {});
        return;
      }
      if (response.status === 426 || response.status === 409) {
        const rejection = await readSessionProtocolRejection(response);
        if (disposed || signal.aborted) return;
        if (rejection) {
          terminateProtocolError(rejection);
          return;
        }
        options.onEvent({ source: "unavailable" });
        return;
      }
      if (response.status === 400 || response.status === 413 || response.status === 503) {
        const reason = historyErrorForStatus(response.status, await sessionReadErrorReason(response));
        if (!disposed && !signal.aborted) {
          options.onEvent(reason
            ? { source: "rest", live, historyError: reason, historyQueryKey: query.key }
            : { source: "unavailable" });
        }
        return;
      }
      const history = decodeHistoryPage(await readSessionJson(response, HISTORY_BYTES));
      if (!disposed && !signal.aborted) {
        options.onEvent({ source: "rest", live, history, historyQueryKey: query.key });
      }
    } catch {
      if (!disposed && !signal.aborted) options.onEvent({ source: "unavailable" });
    } finally {
      signal.removeEventListener("abort", onAbort);
    }
  }

  function fail(candidate: WebSocket | null): void {
    if (disposed || candidate !== socket) return;
    retireSocket();
    const needsFallback = fallback === null;
    if (needsFallback) fallback = startAbortablePolling(readFallback, 2_000, 10_000, scheduler);
    const delay = Math.min(30_000, 1_000 * 2 ** Math.min(failures++, 5));
    retry = scheduler.set(connect, delay);
    // Reconnect attempts cannot revoke a healthy bounded REST fallback.
    if (needsFallback) options.onEvent({ source: "unavailable" });
  }

  function connect(): void {
    if (disposed) return;
    let candidate: WebSocket;
    try {
      candidate = openSocket(socketUrl.href);
    } catch {
      fail(null);
      return;
    }
    socket = candidate;
    const apply = createPagedSessionStream();
    handshake = scheduler.set(() => fail(candidate), 10_000);
    candidate.onmessage = event => {
      if (disposed || socket !== candidate) return;
      let update;
      try {
        update = apply(event.data);
      } catch {
        fail(candidate);
        return;
      }
      scheduler.clear(handshake);
      handshake = undefined;
      failures = 0;
      stopFallback();
      options.onEvent({ source: "stream", ...update });
    };
    candidate.onerror = candidate.onclose = () => fail(candidate);
  }

  connect();
  return {
    dispose() {
      if (disposed) return;
      disposed = true;
      scheduler.clear(retry);
      stopFallback();
      retireSocket();
    },
  };
}

export type FencedPagedSessionFenceReason =
  | "workspace-closing"
  | "workspace-switched"
  | "backend-unavailable"
  | "protocol-disabled";

export interface FencedPagedSessionBinding {
  fenceToken: string;
  generation: number;
  backendUrl: string;
  workspaceIdentity: string;
  sessionReadProtocol: 2;
}

export type FencedPagedSessionReadEvent =
  | { kind: "ready"; binding: FencedPagedSessionBinding }
  | { kind: "fenced"; fenceToken: string | null; reason: FencedPagedSessionFenceReason };

export interface PagedSessionReadBridge {
  getBinding?: () => Promise<FencedPagedSessionBinding | null>;
  onFenceEvent: (callback: (event: FencedPagedSessionReadEvent) => void) => () => void;
}

export interface FencedPagedSessionReaderOptions {
  bridge: PagedSessionReadBridge;
  onEvent(event: SessionReadEvent, binding: FencedPagedSessionBinding): void;
  onBindingChange?: (binding: FencedPagedSessionBinding | null, reason?: FencedPagedSessionFenceReason) => void;
  historyQuery?: () => PagedSessionFallbackHistoryQuery | null;
  createSocket?: (url: string) => WebSocket;
  fetch?: typeof backendFetch;
  scheduler?: PollScheduler;
}

/**
 * Binds version-2 session reads to Electron main's per-opening fence events.
 * Synchronously tears down and fences the active WebSocket and REST fallback
 * across workspace switches, closes, and same-path reopens so buffered frames
 * or late REST responses from a retired opening cannot publish.
 */
export function createFencedPagedSessionReader(
  options: FencedPagedSessionReaderOptions,
): { dispose(): void; getActiveBinding(): FencedPagedSessionBinding | null } {
  let disposed = false;
  let activeBinding: FencedPagedSessionBinding | null = null;
  let activeSubscription: { dispose(): void } | null = null;

  function retireActive(reason?: FencedPagedSessionFenceReason, notify = true): void {
    const hadActive = activeBinding !== null || activeSubscription !== null;
    activeBinding = null;
    const retired = activeSubscription;
    activeSubscription = null;
    retired?.dispose();
    if (notify && hadActive) options.onBindingChange?.(null, reason);
  }

  const unsubscribe = options.bridge.onFenceEvent((ipcEvent) => {
    if (disposed) return;
    if (ipcEvent.kind === "fenced") {
      if (ipcEvent.fenceToken !== null && activeBinding && ipcEvent.fenceToken !== activeBinding.fenceToken) return;
      retireActive(ipcEvent.reason, true);
      return;
    }
    const nextBinding = ipcEvent.binding;
    if (activeBinding && activeBinding.fenceToken === nextBinding.fenceToken) return;
    if (!negotiatedSessionReadBase(nextBinding)) {
      retireActive("protocol-disabled", true);
      return;
    }
    retireActive("workspace-switched", false);
    const capturedFenceToken = nextBinding.fenceToken;
    activeBinding = nextBinding;
    options.onBindingChange?.(nextBinding);
    if (disposed || activeBinding?.fenceToken !== capturedFenceToken) return;
    const subscription = startPagedSessionReads({
      binding: nextBinding,
      historyQuery: options.historyQuery,
      createSocket: options.createSocket,
      fetch: options.fetch,
      scheduler: options.scheduler,
      onEvent(event) {
        if (disposed || activeBinding?.fenceToken !== capturedFenceToken) return;
        options.onEvent(event, nextBinding);
      },
    });
    if (!subscription) {
      if (activeBinding?.fenceToken === capturedFenceToken) {
        activeBinding = null;
        options.onBindingChange?.(null, "protocol-disabled");
      }
      return;
    }
    if (disposed || activeBinding?.fenceToken !== capturedFenceToken) {
      subscription.dispose();
      return;
    }
    activeSubscription = subscription;
  });

  return {
    getActiveBinding() {
      return activeBinding ? { ...activeBinding } : null;
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      unsubscribe();
      retireActive(undefined, false);
    },
  };
}
