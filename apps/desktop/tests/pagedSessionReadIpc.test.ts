import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import type { IpcMainInvokeEvent } from "electron";
import type { BackendLifecycleEvent, BackendLifecycleWorkspace } from "../electron/backendLifecycleEvent.ts";
import {
  canonicalizePagedSessionReadBinding,
  canonicalizePagedSessionReadIpcEvent,
  formatSessionReadCapabilityHeader,
  installPagedSessionReadIpc,
  PAGED_SESSION_READ_FENCE_CHANNEL,
  PAGED_SESSION_READ_GET_BINDING_CHANNEL,
  parseSessionReadProtocolRejection,
  SESSION_READ_PROTOCOL_HEADER,
  SESSION_READ_PROTOCOL_MISMATCH_REASON,
  SESSION_READ_UPGRADE_HEADER_VALUE,
  SESSION_READ_UPGRADE_REQUIRED_REASON,
  STAGED_SESSION_READ_PROTOCOL,
  subscribePagedSessionReadFence,
  type PagedSessionReadBindingSnapshot,
  type PagedSessionReadIpcEvent,
} from "../electron/pagedSessionReadIpc.ts";
import {
  createFencedPagedSessionReader,
  type PagedSessionReadBridge,
  type SessionReadEvent,
} from "../src/pagedSessionReads.ts";

const workspace = (workspaceIdentity: string): BackendLifecycleWorkspace => ({
  path: workspaceIdentity,
  workspaceIdentity,
  repo_root: workspaceIdentity,
  branch: "main",
  dirty: false,
  lastActiveSessionId: null,
  activeHarnessIds: ["codex"],
  activeHarnessRevision: 1,
});

const liveSummary = (id: string) => ({
  id,
  title: id,
  createdAt: "2026-01-01T00:00:00Z",
  revision: "1",
  organizationRevision: "0",
  state: "active",
  recency: 1_767_225_600_000_000,
  summary: null,
  repository: null,
  branch: null,
  harness: "codex",
  model: "fixture",
  nativeId: null,
  previewTruncated: false,
  lifecyclePhase: "active",
});

const historyPage = (id: string, generation = "9007199254740993") => ({
  rows: [{ ...liveSummary(id), state: "closed" }],
  hasMore: false,
  cursor: null,
  generation,
});

const streamSnapshot = (instance: string, id: string, generation = "9007199254740993") => ({
  version: 2,
  reset: true,
  instance,
  sequence: 0,
  changed: [liveSummary(id)],
  removed: [],
  history_changed: generation,
});

const streamDelta = (instance: string, base: number, changes: object = {}) => ({
  version: 2,
  reset: false,
  instance,
  base,
  sequence: base + 1,
  changed: [],
  removed: [],
  ...changes,
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(next => { resolve = next; });
  return { promise, resolve };
}

const settle = () => new Promise<void>(resolve => setImmediate(resolve));

function mainProcessHarness(options: { enabled?: boolean; windowDestroyed?: boolean } = {}) {
  let enabled = options.enabled ?? true;
  let generation = 0;
  let tokenSeq = 0;
  const handlers = new Map<string, (event: IpcMainInvokeEvent, ...args: unknown[]) => unknown>();
  const sent: Array<{ channel: string; payload: unknown }> = [];
  const mainFrame = {
    send(channel: string, payload: unknown) {
      sent.push({ channel, payload });
    },
  };
  const foreignFrame = { send() { throw new Error("foreign frame must never receive fence events"); } };
  const window = {
    isDestroyed: () => options.windowDestroyed ?? false,
    webContents: {
      isDestroyed: () => options.windowDestroyed ?? false,
      mainFrame,
    },
  };
  const owner = installPagedSessionReadIpc({
    ipc: {
      handle(channel, listener) {
        handlers.set(channel, listener as (event: IpcMainInvokeEvent, ...args: unknown[]) => unknown);
      },
    },
    runtime: {
      getGeneration: () => generation,
    },
    getWindow: () => window as never,
    isProtocolEnabled: () => enabled,
    mintFenceToken: (gen, seq) => `fence-${gen}-${seq}-${++tokenSeq}`,
  });

  const invokeAs = (frame: unknown) => {
    const handler = handlers.get(PAGED_SESSION_READ_GET_BINDING_CHANNEL);
    assert.ok(handler, "get-binding IPC handler should be registered");
    return handler({ senderFrame: frame } as IpcMainInvokeEvent);
  };

  return {
    owner,
    sent,
    mainFrame,
    foreignFrame,
    setEnabled(next: boolean) { enabled = next; },
    setGeneration(next: number) { generation = next; },
    getBinding: () => invokeAs(mainFrame),
    getBindingAsForeign: () => invokeAs(foreignFrame),
    emitLifecycle(event: BackendLifecycleEvent) {
      owner.onLifecycleChange(event);
    },
  };
}

test("canonicalizers accept exact valid protocol-2 bindings/events and reject malformed payloads", () => {
  const valid: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-abc",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: STAGED_SESSION_READ_PROTOCOL,
  };
  assert.deepEqual(canonicalizePagedSessionReadBinding(valid), valid);
  assert.deepEqual(canonicalizePagedSessionReadIpcEvent({ kind: "ready", binding: valid }), {
    kind: "ready",
    binding: valid,
  });
  assert.deepEqual(
    canonicalizePagedSessionReadIpcEvent({ kind: "fenced", fenceToken: "fence-1-1-abc", reason: "workspace-closing" }),
    { kind: "fenced", fenceToken: "fence-1-1-abc", reason: "workspace-closing" },
  );
  assert.deepEqual(
    canonicalizePagedSessionReadIpcEvent({ kind: "fenced", fenceToken: null, reason: "protocol-disabled" }),
    { kind: "fenced", fenceToken: null, reason: "protocol-disabled" },
  );

  for (const invalidBinding of [
    null,
    [],
    { ...valid, extra: "must-not-cross" },
    { ...valid, sessionReadProtocol: 1 },
    { ...valid, sessionReadProtocol: "2" },
    { ...valid, generation: 0 },
    { ...valid, generation: -1 },
    { ...valid, generation: 1.5 },
    { ...valid, fenceToken: "" },
    { ...valid, fenceToken: "bad\ntoken" },
    { ...valid, workspaceIdentity: "" },
    { ...valid, workspaceIdentity: "/bad\u0000path" },
    { ...valid, backendUrl: "http://example.com:4123" },
    { ...valid, backendUrl: "http://user:pass@127.0.0.1:4123" },
    { ...valid, backendUrl: "http://127.0.0.1:0" },
    { ...valid, backendUrl: "ws://127.0.0.1:4123" },
    Object.defineProperty({ ...valid }, "fenceToken", {
      enumerable: true,
      get() { throw new Error("boom"); },
    }),
  ]) {
    assert.equal(canonicalizePagedSessionReadBinding(invalidBinding), null);
    assert.equal(canonicalizePagedSessionReadIpcEvent({ kind: "ready", binding: invalidBinding }), null);
  }

  for (const invalidEvent of [
    null,
    { kind: "ready", binding: valid, extra: true },
    { kind: "fenced", fenceToken: "fence-1", reason: "unknown-reason" },
    { kind: "fenced", fenceToken: "", reason: "workspace-closing" },
    { kind: "fenced", fenceToken: "fence-1", reason: "workspace-closing", extra: 1 },
    Object.defineProperty({ kind: "fenced", fenceToken: "fence-1", reason: "workspace-closing" }, "reason", {
      enumerable: true,
      get() { throw new Error("boom"); },
    }),
  ]) {
    assert.equal(canonicalizePagedSessionReadIpcEvent(invalidEvent), null);
  }
});

test("installPagedSessionReadIpc keeps production disabled when gated off and rejects foreign frames", () => {
  const closed = mainProcessHarness({ enabled: false });
  closed.setGeneration(1);
  closed.emitLifecycle({ state: "ready", port: 4123, workspace: workspace("/repo-a"), historyDiagnostic: null });
  assert.equal(closed.getBinding(), null);
  assert.equal(closed.owner.getCurrentBinding(), null);
  assert.equal(closed.sent.length, 0);

  const open = mainProcessHarness({ enabled: true });
  open.setGeneration(1);
  open.emitLifecycle({ state: "ready", port: 4123, workspace: workspace("/repo-a"), historyDiagnostic: null });
  assert.notEqual(open.getBinding(), null);
  assert.equal(open.getBindingAsForeign(), null);
});

test("installPagedSessionReadIpc mints unique fence tokens across switches and same-path reopens", () => {
  const h = mainProcessHarness({ enabled: true });
  h.setGeneration(1);
  h.emitLifecycle({ state: "ready", port: 4123, workspace: workspace("/repo-a"), historyDiagnostic: null });
  const first = h.getBinding() as PagedSessionReadBindingSnapshot;
  assert.equal(first.workspaceIdentity, "/repo-a");
  assert.equal(first.backendUrl, "http://127.0.0.1:4123");
  assert.equal(first.generation, 1);
  assert.equal(first.sessionReadProtocol, 2);
  assert.equal(h.owner.assertFenceCurrent(first.fenceToken), true);

  // Closing fences the first opening immediately and clears get-binding.
  h.emitLifecycle({ state: "closing" });
  assert.equal(h.getBinding(), null);
  assert.equal(h.owner.assertFenceCurrent(first.fenceToken), false);
  assert.deepEqual(h.sent.at(-1), {
    channel: PAGED_SESSION_READ_FENCE_CHANNEL,
    payload: { kind: "fenced", fenceToken: first.fenceToken, reason: "workspace-closing" },
  });

  // Same-path, same-port reopen must still mint a strictly new fence token.
  h.setGeneration(2);
  h.emitLifecycle({ state: "ready", port: 4123, workspace: workspace("/repo-a"), historyDiagnostic: null });
  const reopened = h.getBinding() as PagedSessionReadBindingSnapshot;
  assert.notEqual(reopened.fenceToken, first.fenceToken);
  assert.equal(reopened.workspaceIdentity, "/repo-a");
  assert.equal(h.owner.assertFenceCurrent(first.fenceToken), false);
  assert.equal(h.owner.assertFenceCurrent(reopened.fenceToken), true);

  // Direct ready -> ready replacement fences the previous opening before publishing the next.
  h.setGeneration(3);
  h.emitLifecycle({ state: "ready", port: 4124, workspace: workspace("/repo-b"), historyDiagnostic: null });
  const second = h.getBinding() as PagedSessionReadBindingSnapshot;
  assert.equal(second.workspaceIdentity, "/repo-b");
  assert.deepEqual(h.sent.slice(-2), [
    {
      channel: PAGED_SESSION_READ_FENCE_CHANNEL,
      payload: { kind: "fenced", fenceToken: reopened.fenceToken, reason: "workspace-switched" },
    },
    {
      channel: PAGED_SESSION_READ_FENCE_CHANNEL,
      payload: { kind: "ready", binding: second },
    },
  ]);

  // Unexpected backend failure fences the active opening.
  h.emitLifecycle({ state: "unresolved", failure: { code: "cleanup_failed", message: "crashed" } });
  assert.equal(h.getBinding(), null);
  assert.deepEqual(h.sent.at(-1), {
    channel: PAGED_SESSION_READ_FENCE_CHANNEL,
    payload: { kind: "fenced", fenceToken: second.fenceToken, reason: "backend-unavailable" },
  });

  // Out-of-range port (0 or >65535) is rejected and never creates a binding.
  h.setGeneration(4);
  h.emitLifecycle({ state: "ready", port: 0, workspace: workspace("/repo-c"), historyDiagnostic: null });
  h.emitLifecycle({ state: "ready", port: 70_000, workspace: workspace("/repo-c"), historyDiagnostic: null });
  assert.equal(h.getBinding(), null);
});

test("subscribePagedSessionReadFence handles initial hydration, pre-resolve unsubscribe, and load rejection", async () => {
  const validBinding: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-hydrate",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-hydrate",
    sessionReadProtocol: 2,
  };

  // 1. Happy-path initial hydration delivers ready when no live event arrived first.
  const hydrated: PagedSessionReadIpcEvent[] = [];
  const unsubHydrate = subscribePagedSessionReadFence(
    () => () => {},
    () => Promise.resolve(validBinding),
    event => hydrated.push(event),
  );
  await settle();
  assert.deepEqual(hydrated, [{ kind: "ready", binding: validBinding }]);
  unsubHydrate();

  // 2. Unsubscribing before initial binding resolves suppresses late delivery.
  const suppressed: PagedSessionReadIpcEvent[] = [];
  const pendingInitial = deferred<unknown>();
  const unsubEarly = subscribePagedSessionReadFence(
    () => () => {},
    () => pendingInitial.promise,
    event => suppressed.push(event),
  );
  unsubEarly();
  pendingInitial.resolve(validBinding);
  await settle();
  assert.deepEqual(suppressed, []);

  // 3. Initial loadBinding rejection is swallowed and subsequent live events still deliver.
  const afterReject: PagedSessionReadIpcEvent[] = [];
  let pushLive!: (data: unknown) => void;
  const unsubReject = subscribePagedSessionReadFence(
    listener => { pushLive = listener; return () => {}; },
    () => Promise.reject(new Error("ipc unavailable")),
    event => afterReject.push(event),
  );
  await settle();
  pushLive({ kind: "ready", binding: validBinding });
  assert.deepEqual(afterReject, [{ kind: "ready", binding: validBinding }]);
  unsubReject();
});

test("subscribePagedSessionReadFence discards stale initial binding when a live fence event arrives first", async () => {
  const received: PagedSessionReadIpcEvent[] = [];
  let pushLive!: (data: unknown) => void;
  let unregistered = false;
  const initialLoad = deferred<unknown>();
  const staleBinding: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-stale",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: 2,
  };

  const unsubscribe = subscribePagedSessionReadFence(
    listener => {
      pushLive = listener;
      return () => { unregistered = true; };
    },
    () => initialLoad.promise,
    event => received.push(event),
  );

  // Live fence arrives before initial snapshot resolves.
  pushLive({ kind: "fenced", fenceToken: staleBinding.fenceToken, reason: "workspace-closing" });
  // Malformed payload is ignored.
  pushLive({ kind: "ready", binding: { ...staleBinding, extra: true } });
  initialLoad.resolve(staleBinding);
  await settle();

  assert.deepEqual(received, [
    { kind: "fenced", fenceToken: staleBinding.fenceToken, reason: "workspace-closing" },
  ]);
  unsubscribe();
  assert.equal(unregistered, true);
});

test("createFencedPagedSessionReader fences buffered socket frames and pending REST across switches and same-path reopens", async () => {
  let pushIpc!: (event: PagedSessionReadIpcEvent) => void;
  let bridgeDisposed = false;
  const bridge: PagedSessionReadBridge = {
    onFenceEvent(callback) {
      pushIpc = callback;
      return () => { bridgeDisposed = true; };
    },
  };

  const events: Array<{ fenceToken: string; event: SessionReadEvent }> = [];
  const bindingChanges: Array<string | null> = [];
  const sockets: Array<{
    address: string;
    onmessage: ((event: { data: string }) => void) | null;
    onerror: (() => void) | null;
    onclose: (() => void) | null;
    closed: boolean;
    close(): void;
  }> = [];
  const reads: Array<{ url: URL; signal: AbortSignal; resolve(response: Response): void }> = [];
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let timerId = 0;

  const reader = createFencedPagedSessionReader({
    bridge,
    onBindingChange: binding => bindingChanges.push(binding ? binding.fenceToken : null),
    onEvent: (event, binding) => events.push({ fenceToken: binding.fenceToken, event }),
    createSocket: address => {
      const socket = {
        address,
        onmessage: null,
        onerror: null,
        onclose: null,
        closed: false,
        close() { this.closed = true; },
      };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch: (address, init) => {
      const pending = deferred<Response>();
      reads.push({ url: new URL(address), signal: init?.signal!, resolve: pending.resolve });
      return pending.promise;
    },
    scheduler: {
      set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
      clear(handle) { timers.delete(handle as number); },
    },
  });

  const bindingA: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-a",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: 2,
  };
  pushIpc({ kind: "ready", binding: bindingA });
  // Duplicate ready for the same fenceToken must be a no-op (no socket churn).
  pushIpc({ kind: "ready", binding: { ...bindingA } });
  assert.equal(sockets.length, 1);

  const bufferedOnMessageA = sockets[0].onmessage!;
  bufferedOnMessageA({ data: JSON.stringify(streamSnapshot("inst-a", "live-a")) });
  // Trigger fallback on opening A so a REST read is in-flight when workspace switches.
  sockets[0].onclose!();
  assert.equal(reads.length, 1);
  const inFlightReadA = reads[0];
  assert.equal(inFlightReadA.signal.aborted, false);

  // Switch to same-path reopen A2 (identical backendUrl and workspaceIdentity, new fenceToken).
  const bindingA2: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-2-2-a2",
    generation: 2,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: 2,
  };
  pushIpc({ kind: "fenced", fenceToken: bindingA.fenceToken, reason: "workspace-closing" });
  assert.equal(inFlightReadA.signal.aborted, true);
  assert.equal(sockets[0].closed, true);

  // Buffered network frame and late REST response from opening A must be dropped.
  bufferedOnMessageA({ data: JSON.stringify(streamDelta("inst-a", 0, { changed: [liveSummary("stale-a")] })) });
  inFlightReadA.resolve(Response.json({ rows: [liveSummary("stale-rest-a")] }));
  await settle();

  pushIpc({ kind: "ready", binding: bindingA2 });
  assert.equal(sockets.length, 2);
  sockets[1].onmessage!({ data: JSON.stringify(streamSnapshot("inst-a2", "live-a2")) });
  // Even after A2 is active, late buffered frames from A cannot cross the fence.
  bufferedOnMessageA({ data: JSON.stringify(streamSnapshot("inst-a-late", "stale-a-late")) });

  // Sequence gap on A2 falls back to bounded REST and recovers on negotiated reconnect.
  sockets[1].onmessage!({ data: JSON.stringify(streamDelta("inst-a2", 5, { changed: [liveSummary("gap")] })) });
  assert.equal(reads.length, 2);
  reads[1].resolve(Response.json({ rows: [liveSummary("fallback-live-a2")] }));
  await settle();
  assert.equal(reads.length, 3);
  reads[2].resolve(Response.json(historyPage("closed-a2")));
  await settle();

  const reconnectTimer = [...timers].sort((a, b) => a[1].delay - b[1].delay)[0];
  assert.ok(reconnectTimer);
  timers.delete(reconnectTimer[0]);
  reconnectTimer[1].callback();
  assert.equal(sockets.length, 3);
  sockets[2].onmessage!({ data: JSON.stringify(streamSnapshot("inst-a2-reconnected", "reconnected-a2")) });

  assert.deepEqual(bindingChanges, [bindingA.fenceToken, null, bindingA2.fenceToken]);
  assert.deepEqual(
    events.map(item => ({ fenceToken: item.fenceToken, source: item.event.source })),
    [
      { fenceToken: bindingA.fenceToken, source: "stream" },
      { fenceToken: bindingA.fenceToken, source: "unavailable" },
      { fenceToken: bindingA2.fenceToken, source: "stream" },
      { fenceToken: bindingA2.fenceToken, source: "unavailable" },
      { fenceToken: bindingA2.fenceToken, source: "rest" },
      { fenceToken: bindingA2.fenceToken, source: "stream" },
    ],
  );
  assert.equal(events.some(item => item.event.source === "stream" && item.event.live?.some(r => r.id.startsWith("stale"))), false);

  reader.dispose();
  assert.equal(bridgeDisposed, true);
  assert.equal(sockets[2].closed, true);
  assert.equal(timers.size, 0);
});

test("createFencedPagedSessionReader handles direct replacement, stale fence tokens, invalid bindings, and sync socket throw", async () => {
  let pushIpc!: (event: PagedSessionReadIpcEvent) => void;
  const bridge: PagedSessionReadBridge = {
    onFenceEvent(callback) {
      pushIpc = callback;
      return () => {};
    },
  };

  const trace: string[] = [];
  const sockets: Array<{
    onmessage: ((event: { data: string }) => void) | null;
    onerror: (() => void) | null;
    onclose: (() => void) | null;
    closed: boolean;
    close(): void;
  }> = [];
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let timerId = 0;
  let throwNextSocket = false;
  let disposeOnUnavailable = false;
  let readerRef: ReturnType<typeof createFencedPagedSessionReader> | null = null;

  const reader = createFencedPagedSessionReader({
    bridge,
    onBindingChange(binding, reason) {
      trace.push(binding ? `binding:${binding.fenceToken}` : `binding:null:${reason ?? "none"}`);
    },
    onEvent(event, binding) {
      trace.push(`event:${binding.fenceToken}:${event.source}`);
      if (disposeOnUnavailable && event.source === "unavailable") {
        disposeOnUnavailable = false;
        readerRef?.dispose();
      }
    },
    createSocket() {
      if (throwNextSocket) {
        throwNextSocket = false;
        throw new Error("socket constructor failed");
      }
      const socket = { onmessage: null, onerror: null, onclose: null, closed: false, close() { this.closed = true; } };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch: () => deferred<Response>().promise,
    scheduler: {
      set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
      clear(handle) { timers.delete(handle as number); },
    },
  });
  readerRef = reader;

  assert.equal(reader.getActiveBinding(), null);
  const bindingA: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-a",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: 2,
  };
  const bindingB: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-2-2-b",
    generation: 2,
    backendUrl: "http://127.0.0.1:4124",
    workspaceIdentity: "/repo-b",
    sessionReadProtocol: 2,
  };

  pushIpc({ kind: "ready", binding: bindingA });
  const copyA = reader.getActiveBinding()!;
  assert.deepEqual(copyA, bindingA);
  copyA.workspaceIdentity = "/mutated";
  assert.equal(reader.getActiveBinding()?.workspaceIdentity, "/repo-a");

  // Direct ready(A) -> ready(B) without an intervening fenced event retires A and starts B.
  pushIpc({ kind: "ready", binding: bindingB });
  assert.equal(sockets[0].closed, true);
  assert.equal(sockets.length, 2);
  assert.deepEqual(reader.getActiveBinding(), bindingB);

  // A stale fenced(A) arriving after B is active must not tear down B.
  pushIpc({ kind: "fenced", fenceToken: bindingA.fenceToken, reason: "workspace-closing" });
  assert.equal(sockets[1].closed, false);
  assert.deepEqual(reader.getActiveBinding(), bindingB);

  // Invalid binding retires B with protocol-disabled.
  pushIpc({ kind: "ready", binding: { ...bindingB, fenceToken: "fence-3-bad", backendUrl: "http://example.com:4124" } });
  assert.equal(sockets[1].closed, true);
  assert.equal(reader.getActiveBinding(), null);

  // Synchronous createSocket throw emits onBindingChange BEFORE onEvent(unavailable),
  // and re-entrant dispose() cleans up all scheduled fallback/reconnect timers.
  trace.length = 0;
  throwNextSocket = true;
  disposeOnUnavailable = true;
  const bindingC: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-4-4-c",
    generation: 4,
    backendUrl: "http://127.0.0.1:4125",
    workspaceIdentity: "/repo-c",
    sessionReadProtocol: 2,
  };
  pushIpc({ kind: "ready", binding: bindingC });
  assert.deepEqual(trace, [
    "binding:fence-4-4-c",
    "event:fence-4-4-c:unavailable",
  ]);
  assert.equal(reader.getActiveBinding(), null);
  assert.equal(timers.size, 0);
});

test("staged pagedSessionRead IPC stays gated closed in main.ts and narrow across preload/renderer", () => {
  const mainSource = readFileSync(new URL("../electron/main.ts", import.meta.url), "utf8");
  const preloadSource = readFileSync(new URL("../electron/preload.ts", import.meta.url), "utf8");
  const windowTypes = readFileSync(new URL("../src/orkworksWindow.d.ts", import.meta.url), "utf8");

  assert.match(mainSource, /installPagedSessionReadIpc\(/);
  assert.match(mainSource, /isProtocolEnabled:\s*\(\)\s*=>\s*false/);
  assert.match(preloadSource, /pagedSessionRead:\s*\{/);
  assert.match(preloadSource, /PAGED_SESSION_READ_GET_BINDING_CHANNEL/);
  assert.match(preloadSource, /PAGED_SESSION_READ_FENCE_CHANNEL/);
  assert.match(preloadSource, /subscribePagedSessionReadFence/);
  assert.match(preloadSource, /canonicalizePagedSessionReadBinding/);
  assert.match(windowTypes, /pagedSessionRead\?:/);
});

test("Electron protocol negotiation header formatting and 426/409 rejection parsing fail closed", () => {
  assert.equal(SESSION_READ_PROTOCOL_HEADER, "x-orkworks-session-read-protocol");
  assert.equal(formatSessionReadCapabilityHeader("legacy-only"), "1");
  assert.equal(formatSessionReadCapabilityHeader("v2-only"), "2");
  assert.equal(formatSessionReadCapabilityHeader("v1-and-v2"), "1,2");

  assert.deepEqual(
    parseSessionReadProtocolRejection(
      426,
      {
        reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
        requiredProtocol: 2,
        supportedProtocols: [2],
      },
      SESSION_READ_UPGRADE_HEADER_VALUE,
    ),
    {
      kind: "upgrade-required",
      reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
      requiredProtocol: 2,
      supportedProtocols: [2],
      upgradeHeader: SESSION_READ_UPGRADE_HEADER_VALUE,
    },
  );

  assert.deepEqual(
    parseSessionReadProtocolRejection(
      409,
      {
        reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON,
        storageFormat: 1,
        supportedProtocols: [1],
      },
    ),
    {
      kind: "protocol-mismatch",
      reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON,
      storageFormat: 1,
      supportedProtocols: [1],
    },
  );

  // Wrong status, extra keys, empty/duplicate/out-of-range protocol lists, and spoofed reasonCodes fail closed.
  for (const [status, body, header] of [
    [500, { reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON, requiredProtocol: 2, supportedProtocols: [2] }, null],
    [426, { reasonCode: "protocol_upgrade_required", requiredProtocol: 2, supportedProtocols: [2] }, null],
    [426, { reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON, requiredProtocol: 1, supportedProtocols: [1] }, null],
    [426, { reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON, requiredProtocol: 2, supportedProtocols: [1] }, null],
    [426, { reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON, requiredProtocol: 2, supportedProtocols: [2, 2] }, null],
    [426, { reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON, requiredProtocol: 2, supportedProtocols: [2], extra: true }, null],
    [409, { reasonCode: "conflict" }, null],
    [409, { reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON, storageFormat: 0, supportedProtocols: [1] }, null],
    [409, { reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON, storageFormat: 1, supportedProtocols: [] }, null],
    [409, { reasonCode: SESSION_READ_PROTOCOL_MISMATCH_REASON, storageFormat: 1, supportedProtocols: [256] }, null],
  ] as const) {
    assert.equal(parseSessionReadProtocolRejection(status, body, header), null);
  }

  // Control characters in Upgrade header are dropped to null without failing valid 426 JSON.
  assert.equal(
    parseSessionReadProtocolRejection(
      426,
      {
        reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
        requiredProtocol: 2,
        supportedProtocols: [2],
      },
      "orkworks-session-read/2\r\nX-Injected: 1",
    )?.upgradeHeader,
    null,
  );
});

test("createFencedPagedSessionReader surfaces 426 protocol-error and recovers on a new ready binding", async () => {
  let pushIpc: (event: PagedSessionReadIpcEvent) => void = () => {};
  const bridge: PagedSessionReadBridge = {
    onFenceEvent(callback) {
      pushIpc = callback;
      return () => {};
    },
  };
  const sockets: Array<{ closed: boolean; onclose: (() => void) | null; onerror: (() => void) | null; onmessage: ((e: { data: string }) => void) | null; close(): void }> = [];
  const reads: Array<{ url: string; resolve(response: Response): void }> = [];
  const timers = new Map<number, () => void>();
  let nextTimer = 0;
  const received: Array<{ fenceToken: string; event: SessionReadEvent }> = [];

  const reader = createFencedPagedSessionReader({
    bridge,
    onEvent(event, binding) {
      received.push({ fenceToken: binding.fenceToken, event });
    },
    createSocket() {
      const socket = { closed: false, onclose: null, onerror: null, onmessage: null, close() { this.closed = true; } };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch(url) {
      return new Promise<Response>((resolve) => {
        reads.push({ url: String(url), resolve });
      });
    },
    scheduler: {
      set(callback) { const id = ++nextTimer; timers.set(id, callback); return id; },
      clear(handle) { timers.delete(handle as number); },
    },
  });

  const bindingA: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-1-1-a",
    generation: 1,
    backendUrl: "http://127.0.0.1:4123",
    workspaceIdentity: "/repo-a",
    sessionReadProtocol: STAGED_SESSION_READ_PROTOCOL,
  };
  pushIpc({ kind: "ready", binding: bindingA });
  sockets[0].onclose!();
  reads[0].resolve(new Response(
    JSON.stringify({
      reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
      requiredProtocol: 2,
      supportedProtocols: [2],
    }),
    { status: 426, headers: { "Content-Type": "application/json", Upgrade: SESSION_READ_UPGRADE_HEADER_VALUE } },
  ));
  await new Promise((resolve) => setTimeout(resolve, 0));

  assert.deepEqual(received.at(-1), {
    fenceToken: "fence-1-1-a",
    event: {
      source: "protocol-error",
      error: {
        kind: "upgrade-required",
        reasonCode: SESSION_READ_UPGRADE_REQUIRED_REASON,
        requiredProtocol: 2,
        supportedProtocols: [2],
        upgradeHeader: SESSION_READ_UPGRADE_HEADER_VALUE,
      },
    },
  });
  assert.equal(timers.size, 0);

  // Switching to a new workspace opening restores a fresh live subscription.
  const bindingB: PagedSessionReadBindingSnapshot = {
    fenceToken: "fence-2-2-b",
    generation: 2,
    backendUrl: "http://127.0.0.1:4124",
    workspaceIdentity: "/repo-b",
    sessionReadProtocol: STAGED_SESSION_READ_PROTOCOL,
  };
  pushIpc({ kind: "ready", binding: bindingB });
  assert.equal(sockets.length, 2);
  assert.deepEqual(reader.getActiveBinding(), bindingB);
  reader.dispose();
});
