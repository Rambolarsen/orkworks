import assert from "node:assert/strict";
import test from "node:test";
import { startPagedSessionReads, type SessionReadEvent } from "../src/pagedSessionReads.ts";

const origin = "http://127.0.0.1:1234";
const summary = (id: string, title = id) => ({
  id,
  title,
  createdAt: "2026-01-01T00:00:00Z",
  revision: "18446744073709551614",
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
});
const live = (id: string, title = id) => ({ ...summary(id, title), lifecyclePhase: "active" });
const page = (id: string, generation = "9007199254740993") => ({
  rows: [{ ...summary(id), state: "closed" }],
  hasMore: false,
  cursor: null,
  generation,
});
const snapshot = (instance: string, id: string) => ({
  version: 2, reset: true, instance, sequence: 0, changed: [live(id)], removed: [],
  history_changed: "9007199254740993",
});
const delta = (instance: string, base: number, changes: object = {}) => ({
  version: 2, reset: false, instance, base, sequence: base + 1, changed: [], removed: [],
  ...changes,
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(next => { resolve = next; });
  return { promise, resolve };
}

function harness() {
  const events: SessionReadEvent[] = [];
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
  function start(workspaceIdentity = "/workspace", sessionReadProtocol: unknown = 2, backendUrl = origin) {
    return startPagedSessionReads({
      binding: { backendUrl, workspaceIdentity, sessionReadProtocol },
      onEvent: event => events.push(event),
      createSocket: address => {
        const socket = { address, onmessage: null, onerror: null, onclose: null, closed: false, close() { this.closed = true; } };
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      fetch: (address, init) => {
        const pending = deferred<Response>();
        reads.push({ url: new URL(address), signal: init?.signal!, resolve: pending.resolve });
        assert.equal(init?.redirect, "error");
        return pending.promise;
      },
      scheduler: {
        set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
        clear(handle) { timers.delete(handle as number); },
      },
    });
  }
  return { start, events, sockets, reads, timers,
    receive(index: number, value: unknown) { sockets[index].onmessage?.({ data: JSON.stringify(value) }); },
    runTimer() {
      const earliest = [...timers].sort((a, b) => a[1].delay - b[1].delay)[0];
      assert.ok(earliest, "a transport timer was scheduled");
      timers.delete(earliest[0]);
      earliest[1].callback();
    },
  };
}

const settle = () => new Promise<void>(resolve => setImmediate(resolve));

test("only the exact selected workspace version enables the staged reader", () => {
  const fixture = harness();
  for (const protocol of [null, 1, 3, "2"]) assert.equal(fixture.start("/workspace", protocol), null);
  assert.equal(fixture.sockets.length, 0);
  assert.equal(fixture.reads.length, 0);
  const subscription = fixture.start("/repo with spaces")!;
  const url = new URL(fixture.sockets[0].address);
  assert.equal(url.origin, "ws://127.0.0.1:1234");
  assert.equal(url.pathname, "/workspace/updates");
  assert.equal(url.searchParams.get("sessionReadProtocol"), "2");
  assert.equal(url.searchParams.get("workspace"), "/repo with spaces");
  assert.equal(fixture.reads.length, 0);
  fixture.receive(0, snapshot("current-instance", "running"));
  assert.deepEqual(fixture.events, [{
    source: "stream", live: [live("running")], historyGeneration: "9007199254740993",
  }]);
  subscription.dispose();
  assert.equal(fixture.timers.size, 0);
});

test("a sequence gap uses bounded REST until a fresh stream snapshot wins", async () => {
  const fixture = harness();
  const subscription = fixture.start()!;
  fixture.receive(0, snapshot("first", "running"));
  fixture.receive(0, delta("first", 0, { history_changed: "9007199254740994" }));
  assert.deepEqual(fixture.events.at(-1), { source: "stream", historyGeneration: "9007199254740994" });
  fixture.receive(0, delta("first", 1, { changed: [live("next-live")], removed: ["running"] }));
  assert.deepEqual(fixture.events.at(-1), { source: "stream", live: [live("next-live")] });
  const oldFrame = fixture.sockets[0].onmessage!;
  fixture.receive(0, delta("first", 3, { changed: [live("should-not-publish")] }));
  assert.equal(fixture.sockets[0].closed, true);
  assert.deepEqual(fixture.events.at(-1), { source: "unavailable" });
  assert.equal(fixture.reads[0].url.pathname, "/sessions/live");
  fixture.reads[0].resolve(Response.json({ rows: [live("fallback")] }));
  await settle();
  assert.equal(fixture.reads[1].url.pathname, "/sessions/history");
  assert.equal(fixture.reads[1].url.search, "?limit=50");
  fixture.reads[1].resolve(Response.json(page("history")));
  await settle();
  assert.deepEqual(fixture.events.at(-1), { source: "rest", live: [live("fallback")], history: page("history") });

  fixture.runTimer();
  assert.equal(fixture.sockets.length, 2);
  const newSnapshot = snapshot("second", "replacement");
  fixture.receive(1, newSnapshot);
  oldFrame({ data: JSON.stringify(snapshot("buffered", "stale")) });
  assert.deepEqual(fixture.events.at(-1), {
    source: "stream", live: [live("replacement")], historyGeneration: newSnapshot.history_changed,
  });
  assert.equal(fixture.timers.size, 0);
  subscription.dispose();
});

test("disposing a workspace retires pending REST and buffered messages even on a same-path reopen", async () => {
  const fixture = harness();
  const old = fixture.start()!;
  const buffered = fixture.sockets[0].onmessage!;
  fixture.sockets[0].onclose!();
  fixture.reads[0].resolve(Response.json({ rows: [live("stale-live")] }));
  await settle();
  const pendingHistory = fixture.reads[1];
  assert.equal(pendingHistory.signal.aborted, false);

  old.dispose();
  const current = fixture.start()!;
  assert.equal(pendingHistory.signal.aborted, true);
  fixture.receive(1, snapshot("fresh", "new-live"));
  pendingHistory.resolve(Response.json(page("stale-history")));
  buffered({ data: JSON.stringify(snapshot("buffered", "old-live")) });
  await settle();
  assert.deepEqual(fixture.events.slice(1), [{
    source: "stream", live: [live("new-live")], historyGeneration: "9007199254740993",
  }]);
  current.dispose();
});

test("a healthy stream aborts a pending fallback from the same workspace", async () => {
  const fixture = harness();
  const subscription = fixture.start()!;
  // The first frame must establish the negotiated version before it can publish.
  fixture.receive(0, { ...snapshot("wrong", "unverified"), version: 1 });
  const pendingLive = fixture.reads[0];
  fixture.runTimer();
  fixture.receive(1, snapshot("new", "verified"));
  assert.equal(pendingLive.signal.aborted, true);
  pendingLive.resolve(Response.json({ rows: [live("stale")] }));
  await settle();
  assert.equal(fixture.reads.length, 1);
  assert.deepEqual(fixture.events, [
    { source: "unavailable" },
    { source: "stream", live: [live("verified")], historyGeneration: "9007199254740993" },
  ]);
  subscription.dispose();
});

test("fallback rejects oversized bodies and incomplete pages without publishing an empty snapshot", async () => {
  for (const badHistory of [
    new Response("".padEnd(256 * 1024 + 1, " ")),
    Response.json({ ...page("incomplete"), hasMore: true, cursor: null }),
    Response.json({ ...page("overflow"), rows: Array.from({ length: 51 }, (_, i) => summary(`row-${i}`)) }),
  ]) {
    const fixture = harness();
    const subscription = fixture.start()!;
    fixture.sockets[0].onerror!();
    fixture.reads[0].resolve(Response.json({ rows: [live("available")] }));
    await settle();
    fixture.reads[1].resolve(badHistory);
    await settle();
    assert.ok(fixture.events.length > 0);
    assert.ok(fixture.events.every(event => event.source === "unavailable"));
    subscription.dispose();
  }
});

test("stream frames enforce a UTF-8 byte limit before parsing", async () => {
  const { createPagedSessionStream, LIVE_BYTES } = await import("../src/pagedSessionWire.ts");
  const text = JSON.stringify({ ...snapshot("oversized", "live"), padding: "é".repeat(LIVE_BYTES / 2) });
  assert.ok(text.length < LIVE_BYTES);
  assert.ok(Buffer.byteLength(text) > LIVE_BYTES);
  assert.throws(() => createPagedSessionStream()(text), /Invalid paged session response/);
});

test("stream and REST rows each fit the 8 KiB encoding budget", async () => {
  const { createPagedSessionStream, decodeLiveResponse, decodeHistoryPage } = await import("../src/pagedSessionWire.ts");
  const title = "é".repeat(4200);
  const large = live("oversized", title);
  const apply = createPagedSessionStream();
  apply(JSON.stringify(snapshot("current", "initial")));
  assert.throws(() => apply(JSON.stringify(delta("current", 0, { changed: [large] }))), /Invalid paged session response/);
  assert.throws(() => decodeLiveResponse({ rows: [large] }), /Invalid paged session response/);
  assert.throws(() => decodeHistoryPage({ ...page("history"), rows: [{ ...summary("old", title), state: "closed" }] }), /Invalid paged session response/);
  assert.equal(apply(JSON.stringify(delta("current", 0, { changed: [live("valid")] }))).live?.length, 2);
});

test("invalid history generations leave both the live baseline and the sequence unchanged", async () => {
  const { createPagedSessionStream, decodeHistoryPage, decodeLiveResponse } = await import("../src/pagedSessionWire.ts");
  const apply = createPagedSessionStream();
  apply(JSON.stringify(snapshot("current", "initial")));
  for (const history_changed of ["9007199254740992", "9007199254740993", "9223372036854775808"]) {
    assert.throws(() => apply(JSON.stringify(delta("current", 0, {
      changed: [live("rejected")], history_changed,
    }))), /Invalid paged session response/);
  }
  const result = apply(JSON.stringify(delta("current", 0, {
    changed: [live("valid")], history_changed: "9007199254740994",
  })));
  assert.deepEqual(result.live?.map(row => row.id), ["valid", "initial"]);
  assert.equal(result.historyGeneration, "9007199254740994");
  assert.throws(() => decodeHistoryPage(page("history", "9223372036854775808")), /Invalid paged session response/);
  assert.throws(() => decodeLiveResponse({
    rows: [{ ...live("invalid"), revision: "18446744073709551616" }],
  }), /Invalid paged session response/);
});

test("fallback respects dynamic historyQuery, skips history when null, and surfaces typed history errors", async () => {
  const events: SessionReadEvent[] = [];
  const sockets: Array<{ onclose: (() => void) | null; onerror: (() => void) | null; onmessage: ((e: { data: string }) => void) | null; close(): void }> = [];
  const reads: Array<{ url: URL; resolve(response: Response): void }> = [];
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let timerId = 0;
  let activeQuery: { key: string; params: URLSearchParams } | null = {
    key: "archived",
    params: new URLSearchParams({ limit: "50", state: "archived", q: "fix" }),
  };

  const subscription = startPagedSessionReads({
    binding: { backendUrl: origin, workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onEvent: event => events.push(event),
    historyQuery: () => activeQuery,
    createSocket: () => {
      const socket = { onmessage: null, onerror: null, onclose: null, close() {} };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch: address => {
      const pending = deferred<Response>();
      reads.push({ url: new URL(address), resolve: pending.resolve });
      return pending.promise;
    },
    scheduler: {
      set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
      clear(handle) { timers.delete(handle as number); },
    },
  })!;

  sockets[0].onclose!();
  reads[0].resolve(Response.json({ rows: [live("a")] }));
  await settle();
  assert.equal(reads[1].url.pathname + reads[1].url.search, "/sessions/history?limit=50&state=archived&q=fix");
  reads[1].resolve(Response.json({ reasonCode: "invalid_history_query" }, { status: 400 }));
  await settle();
  assert.deepEqual(events.at(-1), {
    source: "rest",
    live: [live("a")],
    historyError: "invalid_history_query",
    historyQueryKey: "archived",
  });

  activeQuery = null;
  const pollTimer = [...timers].find(([, t]) => t.delay === 2_000)!;
  timers.delete(pollTimer[0]);
  pollTimer[1].callback();
  reads[2].resolve(Response.json({ rows: [live("b")] }));
  await settle();
  assert.equal(reads.length, 3);
  assert.deepEqual(events.at(-1), { source: "rest", live: [live("b")] });
  subscription.dispose();
});

test("startPagedSessionReads halts polling and reconnects on 426 upgrade-required or 409 protocol-mismatch", async () => {
  for (const scenario of [
    {
      name: "426 on /sessions/live",
      failLive: true,
      historyQuery: undefined,
      response: () => new Response(
        JSON.stringify({
          reasonCode: "session_read_protocol_upgrade_required",
          requiredProtocol: 2,
          supportedProtocols: [2],
        }),
        { status: 426, headers: { "Content-Type": "application/json", Upgrade: "orkworks-session-read/2" } },
      ),
      expected: {
        kind: "upgrade-required",
        reasonCode: "session_read_protocol_upgrade_required",
        requiredProtocol: 2,
        supportedProtocols: [2],
        upgradeHeader: "orkworks-session-read/2",
      },
    },
    {
      name: "409 protocol-mismatch on /sessions/history",
      failLive: false,
      historyQuery: undefined,
      response: () => Response.json(
        {
          reasonCode: "session_read_protocol_mismatch",
          storageFormat: 1,
          supportedProtocols: [1],
        },
        { status: 409 },
      ),
      expected: {
        kind: "protocol-mismatch",
        reasonCode: "session_read_protocol_mismatch",
        storageFormat: 1,
        supportedProtocols: [1],
      },
    },
    {
      name: "426 on dynamic filtered /sessions/history",
      failLive: false,
      historyQuery: () => ({ key: "archived", params: new URLSearchParams({ limit: "50", state: "archived" }) }),
      response: () => new Response(
        JSON.stringify({
          reasonCode: "session_read_protocol_upgrade_required",
          requiredProtocol: 2,
          supportedProtocols: [2],
        }),
        { status: 426, headers: { "Content-Type": "application/json", Upgrade: "orkworks-session-read/2" } },
      ),
      expected: {
        kind: "upgrade-required",
        reasonCode: "session_read_protocol_upgrade_required",
        requiredProtocol: 2,
        supportedProtocols: [2],
        upgradeHeader: "orkworks-session-read/2",
      },
    },
  ]) {
    const events: SessionReadEvent[] = [];
    const sockets: Array<{ closed: boolean; onclose: (() => void) | null; onerror: (() => void) | null; onmessage: ((e: { data: string }) => void) | null; close(): void }> = [];
    const reads: Array<{ url: URL; resolve(response: Response): void }> = [];
    const timers = new Map<number, { callback: () => void; delay: number }>();
    let timerId = 0;

    const subscription = startPagedSessionReads({
      binding: { backendUrl: origin, workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
      onEvent: event => events.push(event),
      ...(scenario.historyQuery ? { historyQuery: scenario.historyQuery } : {}),
      createSocket: () => {
        const socket = { closed: false, onmessage: null, onerror: null, onclose: null, close() { this.closed = true; } };
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      fetch: address => {
        const pending = deferred<Response>();
        reads.push({ url: new URL(address), resolve: pending.resolve });
        return pending.promise;
      },
      scheduler: {
        set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
        clear(handle) { timers.delete(handle as number); },
      },
    })!;

    sockets[0].onclose!();
    if (scenario.failLive) {
      reads[0].resolve(scenario.response());
      await settle();
    } else {
      reads[0].resolve(Response.json({ rows: [live("a")] }));
      await settle();
      reads[1].resolve(scenario.response());
      await settle();
    }

    assert.deepEqual(
      events.at(-1),
      { source: "protocol-error", error: scenario.expected },
      scenario.name,
    );
    // All retry and polling timers must be cleared once a terminal protocol rejection arrives.
    assert.equal(timers.size, 0, `${scenario.name} should stop timers`);
    subscription.dispose();
  }

  // Generic 409 conflict or malformed 426 must NOT permanently halt polling/reconnects.
  for (const response of [
    Response.json({ reasonCode: "conflict" }, { status: 409 }),
    new Response("not-json", { status: 426 }),
  ]) {
    const events: SessionReadEvent[] = [];
    const sockets: Array<{ onclose: (() => void) | null; onerror: (() => void) | null; onmessage: ((e: { data: string }) => void) | null; close(): void }> = [];
    const reads: Array<{ resolve(response: Response): void }> = [];
    const timers = new Map<number, { callback: () => void; delay: number }>();
    let timerId = 0;

    const subscription = startPagedSessionReads({
      binding: { backendUrl: origin, workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
      onEvent: event => events.push(event),
      createSocket: () => {
        const socket = { onmessage: null, onerror: null, onclose: null, close() {} };
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      fetch: () => {
        const pending = deferred<Response>();
        reads.push({ resolve: pending.resolve });
        return pending.promise;
      },
      scheduler: {
        set(callback, delay) { timers.set(++timerId, { callback, delay }); return timerId; },
        clear(handle) { timers.delete(handle as number); },
      },
    })!;

    sockets[0].onclose!();
    reads[0].resolve(response);
    await settle();
    assert.deepEqual(events.at(-1), { source: "unavailable" });
    assert.ok(timers.size > 0, "non-protocol errors keep retry/fallback timers active");
    subscription.dispose();
  }
});

test("REST fallback reads declare session-read protocol 2", async () => {
  const declared: Array<string | null> = [];
  const socket = { onmessage: null, onerror: null, onclose: null as (() => void) | null, close() {} };
  const subscription = startPagedSessionReads({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onEvent: () => {},
    createSocket: () => socket as unknown as WebSocket,
    fetch: (_url, init) => {
      declared.push(new Headers(init?.headers).get("x-orkworks-session-read-protocol"));
      return new Promise(() => {});
    },
    scheduler: { set: () => 0, clear: () => {} },
  });
  socket.onclose?.();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(declared, ["2"]);
  subscription?.dispose();
});
