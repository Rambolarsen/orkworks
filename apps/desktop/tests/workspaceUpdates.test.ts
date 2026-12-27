import test from "node:test";
import assert from "node:assert/strict";
import { createStreamState, startWorkspaceUpdates } from "../src/workspaceUpdates.ts";

const row = (id: string, label = id) => ({ id, label, lifecycle: "alive", status: "running", cwd: "/tmp", created_at: "2026-10-24", memoryState: "live", resumeStrategy: "none" });
const header = { version: 1, instance: "sidecar", workspace: "/workspace", generation: 1 };
const snapshot = (sequence = 0) => ({ ...header, type: "snapshot", sequence, sessions: [row("a"), row("b")] });

test("snapshot and changed rows/removals share a cursor with recommendation invalidations", () => {
  const state = createStreamState("/workspace");
  assert.deepEqual(state.apply(snapshot()).sessions?.map(x => x.id), ["a", "b"]);
  assert.equal(state.apply({ ...header, type: "recommendations-invalidated", base: 0, sequence: 1 }).recommendationsInvalidated, true);
  const result = state.apply({ ...header, type: "sessions-delta", base: 1, sequence: 2, changed: [row("a", "new"), row("c")], removed: ["b"], order: ["c", "a"] });
  assert.deepEqual(result.sessions?.map(x => [x.id, x.label]), [["c", "c"], ["a", "new"]]);
});

test("without an explicit order, replacements stay in place and new rows append", () => {
  const state = createStreamState("/workspace");
  state.apply(snapshot());
  const result = state.apply({ ...header, type: "sessions-delta", base: 0, sequence: 1,
    changed: [row("c"), row("a", "updated")], removed: [] });
  assert.deepEqual(result.sessions?.map(({ id, label }) => [id, label]),
    [["a", "updated"], ["b", "b"], ["c", "c"]]);
});

test("gaps, wrong identity, malformed deltas and duplicate IDs never partially apply", () => {
  for (const mutation of [
    { base: 9 }, { instance: "old" }, { workspace: "/old" }, { generation: 2 },
    { changed: [{ id: "bad" }] }, { removed: ["missing"] }, { order: ["a", "a"] },
  ]) {
    const state = createStreamState("/workspace"); state.apply(snapshot());
    assert.throws(() => state.apply({ ...header, type: "sessions-delta", base: 0, sequence: 1, changed: [], removed: [], ...mutation }));
    const valid = state.apply({ ...header, type: "sessions-delta", base: 0, sequence: 1, changed: [row("a", "valid")], removed: [] });
    assert.equal(valid.sessions?.[0].label, "valid");
  }
  assert.throws(() => createStreamState("/workspace").apply({ ...snapshot(), sessions: [row("a"), row("a")] }));
});

test("delta before snapshot and unsupported version require resynchronization", () => {
  assert.throws(() => createStreamState("/workspace").apply({ ...header, type: "sessions-delta", base: 0, sequence: 1, changed: [], removed: [] }));
  assert.throws(() => createStreamState("/workspace").apply({ ...snapshot(), version: 2 }));
});

test("transport adopts only a valid snapshot and restores fallback on a gap; disposal fences old socket", async () => {
  const sockets: Array<{ onmessage: ((e: {data:string}) => void) | null; onclose: (() => void) | null; onerror: (()=>void)|null; close():void; send(s:string):void }> = [];
  const timers = new Map<unknown, () => void>(); let timerId = 0;
  const health: boolean[] = []; const lists: string[][] = [];
  const stream = startWorkspaceUpdates({
    workspacePath: "/workspace", getBackendUrl: async () => "http://localhost:1234",
    createSocket: address => {
      const url = new URL(address);
      assert.equal(url.searchParams.get("capability"), "status-enrichment-v1");
      assert.equal(url.searchParams.get("snapshot"), "status-first");
      const socket = { onmessage: null, onclose: null, onerror: null, close() {}, send(_s:string) {} };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    scheduler: { set: callback => { timers.set(++timerId, callback); return timerId; }, clear: handle => { timers.delete(handle); } },
    onHealthy: value => health.push(value), onSessions: rows => lists.push(rows.map(x => x.id)), onRecommendationsInvalidated: () => {},
  });
  await Promise.resolve(); await Promise.resolve();
  sockets[0].onmessage?.({ data: JSON.stringify(snapshot()) });
  assert.deepEqual(health, [false, true]); assert.deepEqual(lists, [["a", "b"]]);
  sockets[0].onmessage?.({ data: JSON.stringify({ ...header, type: "sessions-delta", base: 99, sequence: 100, changed: [], removed: [] }) });
  assert.equal(health.at(-1), false);
  stream.dispose(); const count = lists.length;
  sockets[0].onmessage?.({ data: JSON.stringify(snapshot()) });
  assert.equal(lists.length, count); assert.equal(timers.size, 0);
});

test("heartbeats renew liveness only after the first workspace snapshot", async () => {
  const sockets: Array<{
    onmessage: ((event: { data: string }) => void) | null;
    onclose: (() => void) | null;
    onerror: (() => void) | null;
    closed: boolean;
    close(): void;
  }> = [];
  const timers = new Map<number, { at: number; callback: () => void }>();
  let now = 0;
  let timerId = 0;
  const advanceTo = (until: number) => {
    for (;;) {
      const next = [...timers].sort((left, right) => left[1].at - right[1].at)[0];
      if (!next || next[1].at > until) break;
      const [id, { at, callback }] = next;
      now = at;
      timers.delete(id);
      callback();
    }
    now = until;
  };
  const health: boolean[] = [];
  const published: string[][] = [];
  const stream = startWorkspaceUpdates({
    workspacePath: "/workspace",
    getBackendUrl: async () => "http://localhost:1234",
    createSocket: () => {
      const socket = {
        onmessage: null,
        onclose: null,
        onerror: null,
        closed: false,
        close() { this.closed = true; },
      };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    scheduler: {
      set(callback, delay) { timers.set(++timerId, { at: now + delay, callback }); return timerId; },
      clear(handle) { timers.delete(handle as number); },
    },
    onHealthy: value => health.push(value),
    onSessions: rows => published.push(rows.map(session => session.id)),
    onRecommendationsInvalidated() {},
  });

  try {
    await Promise.resolve();
    const first = sockets[0];
    const staleMessage = first.onmessage!;
    const heartbeat = { data: JSON.stringify({ type: "heartbeat" }) };
    for (const at of [10_000, 20_000]) {
      advanceTo(at);
      first.onmessage?.(heartbeat);
    }
    advanceTo(29_999);
    assert.equal(first.closed, false);
    advanceTo(30_000);
    assert.equal(first.closed, true, "heartbeats must not postpone the first snapshot deadline");
    staleMessage({ data: JSON.stringify(snapshot()) });
    assert.deepEqual(published, []);
    assert.deepEqual(health, [false]);

    advanceTo(32_000);
    await Promise.resolve();
    const retry = sockets[1];
    retry.onmessage?.({ data: JSON.stringify(snapshot()) });
    assert.deepEqual(published, [["a", "b"]]);
    assert.deepEqual(health, [false, true]);
    advanceTo(55_000);
    retry.onmessage?.(heartbeat);
    advanceTo(70_000);
    assert.equal(retry.closed, false, "an established stream renews its heartbeat deadline");
  } finally {
    stream.dispose();
  }
  assert.equal(timers.size, 0);
});

const splitSnapshot = () => ({ ...snapshot(), capability: "status-enrichment-v1", sessions: [
  { ...row("a"), branch: "main", enrichmentRevision: "r1", enrichment: { state: "ready", checkedAt: 1000 } },
] });
test("rejected status batches preserve membership, enrichment and the cursor for retry", () => {
  const { cwd: _, ...status } = row("a", "updated");
  const delta = { ...header, type: "session-status-delta", base: 0, sequence: 1,
    changed: [{ ...status, enrichmentRevision: "r1" }], removed: [] };
  const state = createStreamState("/workspace");
  const initial = splitSnapshot();
  state.apply({ ...initial, sessions: [...initial.sessions, { ...initial.sessions[0], id: "b", label: "second" }] });

  assert.throws(() => state.apply({ ...delta, removed: ["a"] }));
  assert.throws(() => state.apply({ ...delta, changed: [{ ...status, enrichmentRevision: "r2" }],
    removed: ["b"], order: ["missing"] }));
  const result = state.apply({ ...delta, order: ["b", "a"] });
  assert.deepEqual(result.sessions?.map(({ id, label, branch }) => [id, label, branch]),
    [["b", "second", "main"], ["a", "updated", "main"]]);
});

test("a pending negotiated snapshot establishes status and accepts independently checked enrichment", () => {
  const state = createStreamState("/workspace");
  const { branch: _, ...status } = splitSnapshot().sessions[0];
  const pending = { ...status, cwd: "", enrichment: { state: "pending", checkedAt: null } };
  const result = state.apply({ ...splitSnapshot(), sessions: [pending] });
  assert.equal(result.sessions?.[0].status, "running");
  assert.equal(result.sessions?.[0].repoRoot, undefined);
  assert.deepEqual(result.sessions?.[0].enrichment, pending.enrichment);

  const checked = state.apply({ ...header, type: "session-enrichment-delta", base: 0, sequence: 1,
    changed: [{ id: "a", revision: "r1", data: { cwd: "/workspace", branch: "main" }, state: "ready", checkedAt: 1000 }] });
  assert.equal(checked.sessions?.[0].status, "running");
  assert.equal(checked.sessions?.[0].branch, "main");
  assert.equal(state.expire(6000).sessions?.[0].enrichment?.state, "stale");
});
test("negotiated status preserves enrichment and enrichment cannot roll back newer status", () => {
  const state = createStreamState("/workspace"); state.apply(splitSnapshot());
  const { cwd: _, ...status } = row("a", "new status");
  const next = state.apply({ ...header, type: "session-status-delta", base: 0, sequence: 1,
    changed: [{ ...status, enrichmentRevision: "r1" }], removed: [] });
  assert.equal(next.sessions?.[0].branch, "main");
  const enriched = state.apply({ ...header, type: "session-enrichment-delta", base: 1, sequence: 2,
    changed: [{ id: "a", revision: "r1", data: { cwd: "/new", branch: "feature" }, state: "ready", checkedAt: 2000 }] });
  assert.equal(enriched.sessions?.[0].label, "new status");
  assert.equal(enriched.sessions?.[0].branch, "feature");
});
test("negotiated status clears enrichment on replacement and rejects late results atomically", () => {
  const state = createStreamState("/workspace"); state.apply(splitSnapshot());
  const { cwd: _, ...status } = row("a");
  const next = state.apply({ ...header, type: "session-status-delta", base: 0, sequence: 1,
    changed: [{ ...status, enrichmentRevision: "r2" }], removed: [] });
  assert.equal(next.sessions?.[0].branch, undefined);
  assert.throws(() => state.apply({ ...header, type: "session-enrichment-delta", base: 1, sequence: 2,
    changed: [{ id: "a", revision: "r1", data: { cwd: "/stale" }, state: "ready", checkedAt: 2000 }] }));
  assert.throws(() => state.apply({ ...header, type: "session-status-delta", base: 1, sequence: 2,
    changed: [{ ...status, branch: "injected", enrichmentRevision: "r2" }], removed: [] }));
});
test("unnegotiated clients reject status messages and freshness expires without network traffic", () => {
  const legacy = createStreamState("/workspace"); legacy.apply(snapshot());
  assert.throws(() => legacy.apply({ ...header, type: "session-status-delta", base: 0, sequence: 1, changed: [], removed: [] }));
  const split = createStreamState("/workspace"); split.apply(splitSnapshot());
  assert.equal(split.expire(5999).sessions, undefined);
  assert.equal(split.expire(6000).sessions?.[0].enrichment?.state, "stale");
});

test("status replacement clears optional fields and enrichment clears old document values", () => {
  const state = createStreamState("/workspace");
  const initial = splitSnapshot();
  state.apply({ ...initial, sessions: [{ ...initial.sessions[0], summary: "old", hasOpenablePlan: true }] });
  const { cwd: _, ...status } = row("a");
  const result = state.apply({ ...header, type: "session-status-delta", base: 0, sequence: 1,
    changed: [{ ...status, enrichmentRevision: "r1" }], removed: [] });
  assert.equal(result.sessions?.[0].summary, undefined);
  assert.equal(result.sessions?.[0].hasOpenablePlan, true);
  const enriched = state.apply({ ...header, type: "session-enrichment-delta", base: 1, sequence: 2,
    changed: [{ id: "a", revision: "r1", data: { cwd: "/tmp" }, state: "ready", checkedAt: 2000 }] });
  assert.equal(enriched.sessions?.[0].hasOpenablePlan, undefined);
  assert.equal(enriched.sessions?.[0].branch, undefined);
});
test("an invalid enrichment batch cannot partly update valid rows or advance its cursor", () => {
  const state = createStreamState("/workspace"); state.apply(splitSnapshot());
  const good = { id: "a", revision: "r1", data: { cwd: "/valid", branch: "new" }, state: "ready", checkedAt: 2000 };
  assert.throws(() => state.apply({ ...header, type: "session-enrichment-delta", base: 0, sequence: 1,
    changed: [good, { ...good, id: "missing" }] }));
  const result = state.apply({ ...header, type: "session-enrichment-delta", base: 0, sequence: 1, changed: [good] });
  assert.equal(result.sessions?.[0].branch, "new");
});

test("workspace subscription offers its renderer credential and requests the split stream", async () => {
  const calls: Array<{ url: URL; protocols: string[] }> = [];
  const originalSocket = globalThis.WebSocket;
  globalThis.WebSocket = class {
    constructor(url: string, protocols: string[]) {
      calls.push({ url: new URL(url), protocols });
    }
    close() {}
  } as unknown as typeof WebSocket;
  const globals = globalThis as Record<string, unknown>;
  const originalWindow = Object.getOwnPropertyDescriptor(globals, "window");
  Object.defineProperty(globals, "window", {
    configurable: true,
    value: Object.assign(new EventTarget(), { orkworks: { getBackendToken: () => "fixture-token" } }),
  });
  const stream = startWorkspaceUpdates({
    workspacePath: "/workspace",
    getBackendUrl: async () => "http://localhost:1234",
    onSessions() {},
    onHealthy() {},
    onRecommendationsInvalidated() {},
  });
  try {
    await Promise.resolve();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].url.searchParams.get("capability"), "status-enrichment-v1");
    assert.deepEqual(calls[0].protocols, ["orkworks.v1", "orkworks.token.fixture-token"]);
  } finally {
    stream.dispose();
    globalThis.WebSocket = originalSocket;
    if (originalWindow) Object.defineProperty(globals, "window", originalWindow);
    else delete globals.window;
  }
});

test("enrichment delta retains existing row object when fields and freshness are unchanged", () => {
  const state = createStreamState("/workspace");
  const initial = state.apply({
    ...header,
    type: "snapshot",
    sequence: 0,
    capability: "status-enrichment-v1",
    sessions: [
      { ...row("a"), branch: "main", dirty: false, enrichmentRevision: "r1", enrichment: { state: "ready", checkedAt: 1000 } },
      { ...row("b"), branch: "dev", enrichmentRevision: "r2", enrichment: { state: "ready", checkedAt: 1000 } },
    ],
  }).sessions!;
  const unchanged = state.apply({
    ...header,
    type: "session-enrichment-delta",
    base: 0,
    sequence: 1,
    changed: [
      { id: "a", revision: "r1", data: { cwd: "/tmp", branch: "main", dirty: false }, state: "ready", checkedAt: 1000 },
    ],
  }).sessions!;
  assert.strictEqual(unchanged[0], initial[0], "unchanged enrichment entry should retain its row object reference");
  assert.strictEqual(unchanged[1], initial[1], "untouched row should retain its object reference");

  const updated = state.apply({
    ...header,
    type: "session-enrichment-delta",
    base: 1,
    sequence: 2,
    changed: [
      { id: "a", revision: "r1", data: { cwd: "/tmp", branch: "main", dirty: true }, state: "ready", checkedAt: 2000 },
    ],
  }).sessions!;
  assert.notStrictEqual(updated[0], initial[0]);
  assert.equal(updated[0].dirty, true);
  assert.equal(updated[0].enrichment?.checkedAt, 2000);
});

test("expiry replaces only due rows and schedules the next valid timestamp", () => {
  const state = createStreamState("/workspace");
  const initial = state.apply({ ...snapshot(), sessions: [
    { ...row("later"), enrichment: { state: "ready", checkedAt: 1000 } },
    { ...row("first"), enrichment: { state: "ready", checkedAt: 0 } },
    { ...row("pending"), enrichment: { state: "pending", checkedAt: 0 } },
    { ...row("undated"), enrichment: { state: "ready", checkedAt: null } },
    { ...row("same deadline"), enrichment: { state: "ready", checkedAt: 0 } },
  ] }).sessions!;

  assert.equal(state.nextExpiryAt(), 5000);
  assert.deepEqual(state.expire(4999), {});
  const expired = state.expire(5000).sessions!;
  assert.deepEqual(expired.map(item => item.enrichment?.state), ["ready", "stale", "pending", "ready", "stale"]);
  assert.equal(initial[1].enrichment?.state, "ready");
  for (const index of [0, 2, 3]) assert.equal(expired[index], initial[index]);
  assert.equal(state.nextExpiryAt(), 6000);
  assert.deepEqual(state.expire(5000), {});
  assert.equal(state.expire(6000).sessions?.[0].enrichment?.state, "stale");
  assert.equal(state.nextExpiryAt(), null);
});

test("workspace updates only arms an expiry timer while ready rows exist and disarms once stale", async () => {
  const sockets: Array<{
    onmessage: ((event: { data: string }) => void) | null;
    onclose: (() => void) | null;
    onerror: (() => void) | null;
    close(): void;
  }> = [];
  const timers = new Map<number, { at: number; delay: number; callback: () => void }>();
  const originalNow = Date.now;
  let now = 1_000;
  Date.now = () => now;
  let timerId = 0;
  const nonHeartbeatDelays: number[] = [];
  const published: Array<string | undefined> = [];
  const advanceTo = (until: number) => {
    for (;;) {
      const next = [...timers].sort((left, right) => left[1].at - right[1].at)[0];
      if (!next || next[1].at > until) break;
      const [id, { at, callback }] = next;
      now = at;
      timers.delete(id);
      callback();
    }
    now = until;
  };
  const stream = startWorkspaceUpdates({
    workspacePath: "/workspace",
    getBackendUrl: async () => "http://localhost:1234",
    createSocket: () => {
      const socket = { onmessage: null, onclose: null, onerror: null, close() {} };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    scheduler: {
      set(callback, delay) {
        if (delay < 30_000) nonHeartbeatDelays.push(delay);
        timers.set(++timerId, { at: now + delay, delay, callback });
        return timerId;
      },
      clear(handle) { timers.delete(handle as number); },
    },
    onHealthy() {},
    onSessions(list) { published.push(list[0]?.enrichment?.state); },
    onRecommendationsInvalidated() {},
  });

  try {
    await Promise.resolve();
    const socket = sockets[0];
    // Before snapshot arrives, no expiry timer should be polling.
    assert.equal(nonHeartbeatDelays.length, 0, "no expiry timer should poll before a ready snapshot arrives");

    socket.onmessage?.({ data: JSON.stringify(splitSnapshot()) });
    assert.deepEqual(published, ["ready"]);
    assert.equal(nonHeartbeatDelays.length, 1, "one expiry timer should be armed for the ready row");

    // Advance past the 5s expiry deadline; row becomes stale and no further expiry timer should run.
    advanceTo(6_000);
    assert.deepEqual(published, ["ready", "stale"]);
    const countAtStale = nonHeartbeatDelays.length;
    advanceTo(20_000);
    assert.equal(nonHeartbeatDelays.length, countAtStale, "stale rows must not keep polling an expiry timer");

    // A fresh ready enrichment re-arms the expiry timer once.
    socket.onmessage?.({
      data: JSON.stringify({
        ...header,
        type: "session-enrichment-delta",
        base: 0,
        sequence: 1,
        changed: [{ id: "a", revision: "r1", data: { cwd: "/tmp", branch: "main" }, state: "ready", checkedAt: 20_000 }],
      }),
    });
    assert.deepEqual(published, ["ready", "stale", "ready"]);
    advanceTo(25_000);
    assert.deepEqual(published, ["ready", "stale", "ready", "stale"]);
  } finally {
    stream.dispose();
    Date.now = originalNow;
  }
});

test("only a SQLite workspace is asked for its stream as paged sessions", async () => {
  const declared: Array<string | null> = [];
  for (const isPaged of [undefined, false, true]) {
    const stream = startWorkspaceUpdates({
      workspacePath: "/workspace", isPaged, getBackendUrl: async () => "http://localhost:1234",
      createSocket: address => {
        const parameters = new URL(address).searchParams;
        assert.equal(parameters.get("capability"), "status-enrichment-v1");
        declared.push(parameters.get("sessionReadProtocol"));
        return { onmessage: null, onclose: null, onerror: null, close() {}, send() {} } as unknown as WebSocket;
      },
      scheduler: { set: () => 0, clear: () => {} },
      onHealthy: () => {}, onSessions: () => {}, onRecommendationsInvalidated: () => {},
    });
    await Promise.resolve(); await Promise.resolve();
    stream.dispose();
  }
  assert.deepEqual(declared, [null, null, "2"]);
});
