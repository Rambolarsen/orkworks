import assert from "node:assert/strict";
import test from "node:test";
import { createPagedSessionsController, type PagedSessionsSnapshot } from "../src/pagedSessionsController.ts";

const createdAt = "2026-01-01T00:00:00Z";
const summary = (id: string, state = "closed") => ({
  id, createdAt, revision: "1", organizationRevision: "0", state, recency: 1_767_225_600_000_000,
  title: id, summary: null, repository: null, branch: null, harness: "codex", model: "fixture",
  nativeId: null, previewTruncated: false,
});
const page = (ids: string[], cursor: string | null = null, generation = "7") => ({
  rows: ids.map(id => summary(id)), cursor, hasMore: cursor !== null, generation,
});
const detail = (id: string, created = createdAt) => ({
  document: { id, createdAt: created, metadataRevision: "1", label: id },
  organization: { state: "closed", revision: "0" },
  availability: { worktree: "not_checked", plan: "not_checked", replay: "not_checked", nativeResume: "not_checked" },
});
const rows = (from: number, count = 50) => Array.from({ length: count }, (_, i) => `history-${from + i}`);
const settle = () => new Promise<void>(resolve => setImmediate(resolve));
function harness() {
  const reads: Array<{ route: string; signal: AbortSignal; settle(response: Response): void }> = [];
  const sockets: Array<{
    onmessage: ((event: { data: string }) => void) | null;
    onclose: (() => void) | null; onerror: (() => void) | null; close(): void;
  }> = [];
  const updates: PagedSessionsSnapshot[] = [];
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let timer = 0;
  function start(workspace = "/workspace", sessionReadProtocol: unknown = 2) {
    return createPagedSessionsController({
      binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: workspace, sessionReadProtocol },
      onChange: snapshot => updates.push(snapshot),
      createSocket() {
        const socket = { onmessage: null, onclose: null, onerror: null, close() {} };
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      fetch(url, init) {
        const path = new URL(url);
        return new Promise(resolve => reads.push({ route: path.pathname + path.search, signal: init?.signal!, settle: resolve }));
      },
      scheduler: {
        set(callback, delay) { timers.set(++timer, { callback, delay }); return timer; },
        clear(handle) { timers.delete(handle as number); },
      },
    });
  }
  const receive = (index: number, value: unknown) =>
    sockets[index].onmessage?.({ data: JSON.stringify(value) });
  return {
    start, reads, sockets, updates, receive,
    initial(index = 0, id = "live", instance = "opening") {
      receive(index, { version: 2, instance, reset: true, sequence: 0, history_changed: "7",
        changed: [{ ...summary(id, "active"), lifecyclePhase: "active" }], removed: [] });
    },
    latest: () => updates.at(-1)!,
    runTimer(delay?: number) {
      const earliest = [...timers]
        .filter(([, timer]) => delay === undefined || timer.delay === delay)
        .sort((a, b) => a[1].delay - b[1].delay)[0];
      assert.ok(earliest, "an update source timer was scheduled");
      timers.delete(earliest[0]);
      earliest[1].callback();
    },
  };
}

test("pages are bounded and selection resolves by exact ID outside the rolling window", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  assert.equal(f.reads[0].route, "/sessions/history?limit=50");
  f.reads[0].settle(Response.json(page(rows(0), "cursor_1")));
  await settle();
  assert.equal(f.latest().history.rows.length, 50);
  assert.equal(f.latest().selection, null);

  const selected = controller.selectSession({ id: "outside-window" });
  assert.equal(f.reads[1].route, "/sessions/outside-window");
  f.reads[1].settle(Response.json(detail("outside-window")));
  await selected;
  assert.equal(f.latest().selection?.status, "ready");
  assert.equal(f.latest().selection?.id, "outside-window");
  const loaded = controller.selectSession({ id: "history-0", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("history-0")));
  await loaded;
  const exact = f.latest().selection;
  assert.equal(exact?.status, "ready");

  for (let i = 1; i <= 4; i++) {
    const pageRead = controller.loadOlder();
    const request = f.reads.at(-1)!;
    assert.equal(request.route, `/sessions/history?limit=50&cursor=cursor_${i}`);
    request.settle(Response.json(page(rows(50 * i), `cursor_${i + 1}`)));
    await pageRead;
  }
  const state = f.latest();
  assert.equal(state.history.rows.length, 200);
  assert.equal(state.history.rows[0].id, "history-50");
  assert.equal(state.history.rows.at(-1)?.id, "history-249");
  assert.equal(state.history.hasEarlier, true);
  assert.equal(state.history.hasMore, true);
  assert.equal(state.selection, exact);
  assert.equal(state.live[0].id, "live");
  controller.dispose();
});

test("a stale cursor reloads the latest first page without losing selection", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "also-live");
  f.reads[0].settle(Response.json(page(["old", "also-live"], "cursor_old")));
  await settle();
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["old"]);
  const selected = controller.selectSession({ id: "old", createdAt });
  f.reads[1].settle(Response.json(detail("old")));
  await selected;
  const exact = f.latest().selection;

  const continuation = controller.loadOlder();
  f.reads[2].settle(Response.json({ reasonCode: "history_changed" }, { status: 409 }));
  await settle();
  assert.equal(f.reads[3].route, "/sessions/history?limit=50");
  assert.equal(f.latest().history.status, "loading");
  f.reads[3].settle(Response.json(page(["new"], "cursor_new", "8")));
  await continuation;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["new"]);
  assert.equal(f.latest().history.generation, "8");
  assert.equal(f.latest().selection, exact);
  controller.dispose();
});

test("stream invalidation retires an in-flight continuation", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["head"], "cursor")));
  await settle();
  const older = controller.loadOlder();
  const pending = f.reads[1];

  f.receive(0, { version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    history_changed: "8", changed: [], removed: [] });
  assert.equal(pending.signal.aborted, true);
  assert.equal(f.reads[2].route, "/sessions/history?limit=50");
  f.reads[2].settle(Response.json(page(["new-head"], null, "8")));
  await settle();
  pending.settle(Response.json(page(["stale-older"], null, "7")));
  await older;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["new-head"]);
  controller.dispose();
});

test("late detail, mismatched identity, and missing detail cannot select another session", async () => {
  const f = harness();
  const controller = f.start()!;
  const old = controller.selectSession({ id: "old" });
  const next = controller.selectSession({ id: "next", createdAt });
  assert.equal(f.reads[0].signal.aborted, true);
  f.reads[1].settle(Response.json(detail("next", "2026-01-02T00:00:00Z")));
  await next;
  f.reads[0].settle(Response.json(detail("old")));
  await old;
  assert.deepEqual(f.latest().selection, { id: "next", createdAt, status: "unavailable" });

  const missing = controller.selectSession({ id: "missing" });
  f.reads[2].settle(Response.json({ reasonCode: "session_not_found" }, { status: 404 }));
  await missing;
  assert.equal(f.latest().selection?.status, "not-found");
  assert.equal(f.latest().selection?.id, "missing");
  controller.dispose();
});

test("a workspace reopen rejects stale history, detail, and buffered transport events", async () => {
  const f = harness();
  const previous = f.start()!;
  f.initial();
  const buffered = f.sockets[0].onmessage!;
  const selection = previous.selectSession({ id: "old-detail" });
  previous.dispose();
  assert.ok(f.reads.slice(0, 2).every(read => read.signal.aborted));

  const next = f.start()!;
  f.initial(1, "current-live", "replacement");
  f.reads[2].settle(Response.json(page(["current-history"])));
  await settle();
  f.reads[0].settle(Response.json(page(["old-history"])));
  f.reads[1].settle(Response.json(detail("old-detail")));
  await selection;
  buffered({ data: JSON.stringify({ version: 2, instance: "buffered", sequence: 0,
    reset: true, changed: [], removed: [], history_changed: "7" }) });
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["current-history"]);
  assert.deepEqual(f.latest().live.map(row => row.id), ["current-live"]);
  assert.equal(f.latest().selection, null);
  next.dispose();
});

test("uses the bounded fallback page and refreshes it when a same-generation stream reconnects", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["original"], "initial_cursor")));
  await settle();
  f.sockets[0].onclose?.();
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.reads[1].route, "/sessions/live");
  f.reads[1].settle(Response.json({ rows: [{ ...summary("fallback-live", "active"), lifecyclePhase: "active" }] }));
  await settle();
  assert.equal(f.reads[2].route, "/sessions/history?limit=50");
  f.reads[2].settle(Response.json(page(["fallback"])));
  await settle();
  assert.equal(f.reads.length, 3);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["fallback"]);

  f.runTimer();
  f.initial(1, "reconnected", "second");
  assert.equal(f.reads[3].route, "/sessions/history?limit=50");
  f.reads[3].settle(Response.json(page(["refreshed"])));
  await settle();
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["refreshed"]);
  assert.equal(f.latest().source, "stream");
  controller.dispose();
});

test("a stream gap retires the old cursor until fallback admits a new head", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["old-head"], "retired_cursor")));
  await settle();
  f.receive(0, { version: 2, instance: "opening", reset: false, base: 7, sequence: 8,
    changed: [], removed: [], history_changed: "8" });
  assert.equal(f.latest().history.status, "unavailable");
  const load = controller.loadOlder();
  assert.deepEqual(f.reads.map(read => read.route), ["/sessions/history?limit=50", "/sessions/live"]);
  await load;
  assert.equal(f.latest().history.hasMore, false);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["old-head"]);

  f.reads[1].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[2].settle(Response.json(page(["new-head"], "current_cursor", "8")));
  await settle();
  assert.equal(f.latest().history.hasMore, true);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["new-head"]);
  controller.dispose();
});

test("a rejected socket retry leaves healthy fallback pagination active", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  f.reads[0].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[1].settle(Response.json(page(["fallback-head"], "older_cursor")));
  await settle();
  f.runTimer();
  const continuation = controller.loadOlder();
  const pending = f.reads[2];
  assert.equal(pending.route, "/sessions/history?limit=50&cursor=older_cursor");

  f.sockets[1].onerror?.();
  assert.equal(pending.signal.aborted, false);
  assert.equal(f.latest().source, "rest");
  pending.settle(Response.json(page(["older"])));
  await continuation;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["fallback-head", "older"]);
  controller.dispose();
});

test("a fallback deadline retires its cursor even when the read settles late", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  f.reads[0].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[1].settle(Response.json(page(["fallback-head"], "retired_cursor")));
  await settle();

  f.runTimer(1_000);
  f.sockets[1].onerror?.();
  f.runTimer(2_000);
  const stalled = f.reads[2];
  assert.equal(stalled.route, "/sessions/live");
  f.runTimer(10_000);
  assert.equal(stalled.signal.aborted, true);
  assert.equal(f.latest().source, "unavailable");
  assert.equal(f.latest().history.hasMore, false);
  await controller.loadOlder();
  assert.equal(f.reads.length, 3);
  stalled.settle(Response.json({ rows: [] }));
  await settle();
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["fallback-head"]);
  assert.equal(f.reads.length, 3);

  f.runTimer(2_000);
  f.sockets[2].onerror?.();
  f.runTimer(2_000);
  f.reads[3].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[4].settle(Response.json(page(["recovered"], "current_cursor")));
  await settle();
  assert.equal(f.latest().source, "rest");
  assert.equal(f.latest().history.hasMore, true);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["recovered"]);
  controller.dispose();
});

test("valid IDs that match list routes still resolve through exact detail", async () => {
  const f = harness();
  const controller = f.start()!;
  for (const [id, path] of [["history", "/sessions/%68istory"], ["live", "/sessions/%6cive"]]) {
    const selecting = controller.selectSession({ id, createdAt });
    assert.equal(f.reads.at(-1)?.route, path);
    f.reads.at(-1)!.settle(Response.json(detail(id)));
    await selecting;
    const selection = f.latest().selection;
    assert.equal(selection?.status, "ready");
    if (selection?.status === "ready") assert.equal(selection.detail.availability.nativeResume, "not_checked");
    assert.equal(selection?.id, id);
  }
  controller.dispose();
});

test("a missing route, wrong detail, or oversized detail preserves selection as unavailable", async () => {
  const f = harness();
  const controller = f.start()!;
  for (const response of [
    new Response("Page not found", { status: 404 }),
    Response.json(detail("another-id")),
    Response.json({ ...detail("selected"), availability: { ...detail("selected").availability, nativeResume: "available" } }),
    Response.json({
      ...detail("selected"),
      document: { ...detail("selected").document, label: "x".repeat(2 * 1024 * 1024) },
    }),
    Response.json({ reasonCode: "session_detail_too_large" }, { status: 413 }),
    Response.json({ reasonCode: "session_detail_unavailable" }, { status: 503 }),
  ]) {
    const selecting = controller.selectSession({ id: "selected", createdAt });
    f.reads.at(-1)!.settle(response);
    await selecting;
    assert.deepEqual(f.latest().selection, { id: "selected", createdAt, status: "unavailable" });
  }
  controller.dispose();
});
