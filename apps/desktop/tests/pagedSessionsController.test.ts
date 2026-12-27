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
  const actions: Array<{
    request: { origin: string; id: string; createdAt: string; organizationRevision: string; state: string; action: string; token: string | null };
    resolve(value?: unknown): void;
    reject(error: Error): void;
  }> = [];
  const resumes: Array<{
    request: { origin: string; id: string; createdAt?: string };
    resolve(value?: unknown): void;
    reject(error: Error): void;
  }> = [];
  const disposedTerminals: string[] = [];
  const sockets: Array<{
    onmessage: ((event: { data: string }) => void) | null;
    onclose: (() => void) | null; onerror: (() => void) | null; close(): void;
  }> = [];
  const updates: PagedSessionsSnapshot[] = [];
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let timer = 0;
  function start(workspace = "/workspace", sessionReadProtocol: unknown = 2, onRead?: (init?: RequestInit) => void) {
    return createPagedSessionsController({
      binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: workspace, sessionReadProtocol },
      onChange: snapshot => updates.push(snapshot),
      executeAction(request) {
        return new Promise((resolve, reject) => actions.push({ request, resolve, reject }));
      },
      executeResume(request) {
        return new Promise((resolve, reject) => resumes.push({ request, resolve, reject }));
      },
      onTerminalDispose(id) {
        disposedTerminals.push(id);
      },
      createSocket() {
        const socket = { onmessage: null, onclose: null, onerror: null, close() {} };
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      fetch(url, init) {
        const path = new URL(url);
        onRead?.(init);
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
    start, reads, actions, resumes, disposedTerminals, sockets, updates, receive,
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

test("REST live polling continues while history stalls and a late page cannot replace newer live rows", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  const live = (id: string) => Response.json({ rows: [{ ...summary(id, "active"), lifecyclePhase: "active" }] });
  f.reads[0].settle(live("first"));
  await settle();
  const pending = f.reads[1];
  assert.equal(pending.route, "/sessions/history?limit=50");
  assert.equal(f.latest().source, "rest");
  assert.deepEqual(f.latest().live.map(row => row.id), ["first"]);
  assert.equal(f.latest().history.status, "loading");

  f.runTimer(2_000);
  assert.equal(f.reads[2].route, "/sessions/live");
  f.reads[2].settle(live("second"));
  await settle();
  assert.equal(f.reads.length, 3, "only one history read may be pending");
  assert.deepEqual(f.latest().live.map(row => row.id), ["second"]);
  pending.settle(Response.json(page(["past"])));
  await settle();
  assert.deepEqual(f.latest().live.map(row => row.id), ["second"]);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["past"]);
  controller.dispose();
});

test("malformed fallback history retires its cursor but live polling and history recovery continue", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  f.reads[0].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[1].settle(Response.json(page(["previous"], "cursor")));
  await settle();

  f.runTimer(2_000);
  f.reads[2].settle(Response.json({ rows: [{ ...summary("current", "active"), lifecyclePhase: "active" }] }));
  await settle();
  f.reads[3].settle(Response.json({ ...page(["bad"]), hasMore: true, cursor: null }));
  await settle();
  assert.equal(f.latest().source, "rest");
  assert.deepEqual(f.latest().live.map(row => row.id), ["current"]);
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.latest().history.hasMore, false);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["previous"]);

  f.runTimer(2_000);
  f.reads[4].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[5].settle(Response.json(page(["new"], null, "8")));
  await settle();
  assert.equal(f.latest().history.status, "ready");
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["new"]);
  controller.dispose();
});

test("a reconnect retires the outstanding fallback page without losing the new snapshot", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  f.reads[0].settle(Response.json({ rows: [] }));
  await settle();
  const stale = f.reads[1];
  f.runTimer(1_000);
  f.initial(1, "current", "reconnected");
  assert.equal(stale.signal.aborted, true);
  f.reads[2].settle(Response.json(page(["fresh"])));
  await settle();
  stale.settle(Response.json(page(["stale"], null, "8")));
  await settle();
  assert.equal(f.latest().source, "stream");
  assert.deepEqual(f.latest().live.map(row => row.id), ["current"]);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["fresh"]);
  controller.dispose();
});

test("fallback refresh preserves the loaded window and yields to explicit pagination", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  f.reads[0].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[1].settle(Response.json(page(["head"], "older")));
  await settle();
  f.runTimer(2_000);
  f.reads[2].settle(Response.json({ rows: [] }));
  await settle();
  assert.equal(f.latest().history.status, "ready");
  const older = controller.loadOlder();
  assert.equal(f.reads[3].signal.aborted, true);
  assert.equal(f.reads[4].route, "/sessions/history?limit=50&cursor=older");
  f.reads[4].settle(Response.json(page(["next"])));
  await older;
  f.reads[3].settle(Response.json(page(["stale"])));
  await settle();
  f.runTimer(2_000);
  f.reads[5].settle(Response.json({ rows: [] }));
  await settle();
  f.reads[6].settle(Response.json(page(["head"], "older")));
  await settle();
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["head", "next"]);
  controller.dispose();
});

test("successful fallback polls recover a failed older read without discarding the window", async () => {
  const f = harness();
  const controller = f.start()!;
  f.sockets[0].onclose?.();
  async function poll() {
    f.reads.at(-1)!.settle(Response.json({ rows: [] }));
    await settle();
    f.reads.at(-1)!.settle(Response.json(page(["head"], "next")));
    await settle();
  }
  await poll();
  const second = controller.loadOlder();
  f.reads.at(-1)!.settle(Response.json(page(["second"], "third")));
  await second;
  const failed = controller.loadOlder();
  f.reads.at(-1)!.settle(Response.json({ reasonCode: "history_unavailable" }, { status: 503 }));
  await failed;
  assert.equal(f.latest().history.status, "unavailable");

  for (let i = 0; i < 2; i++) {
    f.runTimer(2_000);
    await poll();
    assert.equal(f.latest().history.status, "ready");
    assert.equal(f.latest().history.errorReason, undefined);
    assert.deepEqual(f.latest().history.rows.map(row => row.id), ["head", "second"]);
  }
  const retry = controller.loadOlder();
  assert.equal(f.reads.at(-1)!.route, "/sessions/history?limit=50&cursor=third");
  f.reads.at(-1)!.settle(Response.json(page(["third"])));
  await retry;
  controller.dispose();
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
  for (const [response, errorReason] of [
    [new Response("Page not found", { status: 404 }), undefined],
    [Response.json(detail("another-id")), undefined],
    [Response.json({ ...detail("selected"), availability: { ...detail("selected").availability, nativeResume: "bogus_state" } }), undefined],
    [Response.json({ ...detail("selected"), availability: { ...detail("selected").availability, currentBranch: 123 } }), undefined],
    [Response.json({ ...detail("selected"), recorded: { branch: 42 } }), undefined],
    [Response.json({ ...detail("selected"), recorded: null }), undefined],
    [Response.json({
      ...detail("selected"),
      recorded: {
        repository: null,
        branch: null,
        worktreeRoot: null,
        harness: "codex",
        model: "gpt-5",
        summary: null,
        outcome: null,
        createdAt: "",
        lastActivityAt: "",
        nativeId: null,
      },
    }), undefined],
    [Response.json({
      ...detail("selected"),
      recorded: {
        repository: null,
        branch: null,
        worktreeRoot: null,
        harness: "codex",
        model: "gpt-5",
        summary: null,
        outcome: null,
        createdAt,
        lastActivityAt: 123,
        nativeId: null,
      },
    }), undefined],
    [Response.json({
      ...detail("selected"),
      document: { ...detail("selected").document, label: "x".repeat(2 * 1024 * 1024) },
    }), undefined],
    [Response.json({ reasonCode: "session_detail_too_large" }, { status: 413 }), "session_detail_too_large"],
    [Response.json({ reasonCode: "session_detail_unavailable" }, { status: 503 }), "session_detail_unavailable"],
  ] as const) {
    const selecting = controller.selectSession({ id: "selected", createdAt });
    f.reads.at(-1)!.settle(response);
    await selecting;
    assert.deepEqual(f.latest().selection, {
      id: "selected",
      createdAt,
      status: "unavailable",
      ...(errorReason ? { errorReason } : {}),
    });
  }
  controller.dispose();
});

test("state filters and metadata search query the server while preserving active awareness and selection", async () => {
  const f = harness();
  const controller = f.start()!;
  const liveCodex = {
    ...summary("live-codex", "active"),
    lifecyclePhase: "active" as const,
    title: "Cafe\u{301} typing fix",
    harness: "codex",
    repository: "/work/a",
    branch: "feat/search",
    previewTruncated: true,
  };
  const liveClaude = {
    ...summary("live-claude", "active"),
    lifecyclePhase: "active" as const,
    title: "Other session",
    harness: "claude",
    repository: "/work/b",
    branch: "main",
  };
  f.receive(0, {
    version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
    changed: [liveCodex, liveClaude], removed: [],
  });
  assert.equal(f.reads[0].route, "/sessions/history?limit=50");
  f.reads[0].settle(Response.json(page(["initial-history"], "initial_cursor")));
  await settle();

  const selecting = controller.selectSession({ id: "selected-off-page", createdAt });
  f.reads[1].settle(Response.json(detail("selected-off-page")));
  await selecting;
  const exactSelection = f.latest().selection;
  assert.equal(exactSelection?.status, "ready");

  const filtered = controller.setQuery({
    state: "archived",
    harness: "codex",
    repository: "/work/a",
    branch: "feat/search",
    q: "  Cafe\u{301} typ  ",
  });
  assert.equal(
    f.reads[2].route,
    "/sessions/history?limit=50&state=archived&harness=codex&repository=%2Fwork%2Fa&branch=feat%2Fsearch&q=Cafe%CC%81+typ",
  );
  f.reads[2].settle(Response.json(page(["arch-1"], "arch_cursor_1")));
  await filtered;
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-codex", "live-claude"]);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["arch-1"]);
  assert.deepEqual(f.latest().query, {
    state: "archived",
    harness: "codex",
    repository: "/work/a",
    branch: "feat/search",
    q: "Cafe\u{301} typ",
  });
  assert.equal(f.latest().selection, exactSelection);

  const older = controller.loadOlder();
  assert.equal(
    f.reads[3].route,
    "/sessions/history?limit=50&state=archived&harness=codex&repository=%2Fwork%2Fa&branch=feat%2Fsearch&q=Cafe%CC%81+typ&cursor=arch_cursor_1",
  );
  f.reads[3].settle(Response.json({ reasonCode: "history_changed" }, { status: 409 }));
  await settle();
  assert.equal(
    f.reads[4].route,
    "/sessions/history?limit=50&state=archived&harness=codex&repository=%2Fwork%2Fa&branch=feat%2Fsearch&q=Cafe%CC%81+typ",
  );
  f.reads[4].settle(Response.json(page(["arch-2"], null, "8")));
  await older;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["arch-2"]);
  assert.equal(f.latest().history.generation, "8");
  assert.equal(f.latest().selection, exactSelection);

  // Unicode61 tokenization stays server-authoritative (e.g. private-use U+E000 and non-ASCII diacritics like ộ).
  const unicodeSearch = controller.setQuery({ state: "all", harness: "codex", q: "\uE000" });
  assert.equal(f.reads[5].route, "/sessions/history?limit=50&harness=codex&q=%EE%80%80");
  f.reads[5].settle(Response.json(page(["hist-match", "live-codex"], null, "8")));
  await unicodeSearch;
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-codex", "live-claude"]);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["hist-match"]);
  assert.equal(f.latest().selection, exactSelection);
  assert.equal("visibleLive" in f.latest(), false);
  controller.dispose();
});

test("active filter keeps live awareness current without querying history and resumes history on switch back", async () => {
  const f = harness();
  const controller = f.start()!;
  const liveMatch = { ...summary("live-match", "active"), lifecyclePhase: "active" as const, title: "Typing live" };
  const liveOther = { ...summary("live-other", "active"), lifecyclePhase: "active" as const, title: "Build logs" };
  f.receive(0, {
    version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
    changed: [liveMatch, liveOther], removed: [],
  });
  const pendingInitial = f.reads[0];
  const selecting = controller.selectSession({ id: "selected-id", createdAt });
  f.reads[1].settle(Response.json(detail("selected-id")));
  await selecting;
  const exactSelection = f.latest().selection;

  await controller.setQuery({ state: "active" });
  assert.equal(pendingInitial.signal.aborted, true);
  assert.equal(f.reads.length, 2);
  assert.equal(f.latest().history.status, "ready");
  assert.deepEqual(f.latest().history.rows, []);
  assert.equal(f.latest().history.hasMore, false);
  assert.equal(f.latest().history.hasEarlier, false);
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-other", "live-match"]);
  assert.equal(f.latest().selection, exactSelection);

  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    history_changed: "8", changed: [], removed: [],
  });
  assert.equal(f.reads.length, 2);
  assert.equal(f.latest().history.generation, "8");
  await controller.loadOlder();
  assert.equal(f.reads.length, 2);

  const closed = controller.setQuery({ state: "closed" });
  assert.equal(f.reads.length, 3);
  assert.equal(f.reads[2].route, "/sessions/history?limit=50&state=closed");
  f.reads[2].settle(Response.json(page(["closed-1"], null, "8")));
  await closed;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["closed-1"]);
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-other", "live-match"]);
  assert.equal(f.latest().selection, exactSelection);
  controller.dispose();
});

test("changing filters aborts in-flight reads, rejects stale responses, and ignores idempotent queries", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["head"])));
  await settle();

  const first = controller.setQuery({ state: "closed" });
  const closedRead = f.reads[1];
  assert.equal(closedRead.route, "/sessions/history?limit=50&state=closed");

  const second = controller.setQuery({ state: "archived" });
  assert.equal(closedRead.signal.aborted, true);
  const archivedRead = f.reads[2];
  assert.equal(archivedRead.route, "/sessions/history?limit=50&state=archived");

  archivedRead.settle(Response.json(page(["archived-1"])));
  await second;
  closedRead.settle(Response.json(page(["stale-closed"])));
  await first;

  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["archived-1"]);
  assert.equal(f.latest().query.state, "archived");

  await controller.setQuery({ state: "archived", harness: "", q: "   " });
  assert.equal(f.reads.length, 3);
  controller.dispose();
});

test("invalid queries and typed server errors preserve live awareness and selection", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "live-one");
  f.reads[0].settle(Response.json(page(["initial"])));
  await settle();
  const selecting = controller.selectSession({ id: "kept", createdAt });
  f.reads[1].settle(Response.json(detail("kept")));
  await selecting;
  const exactSelection = f.latest().selection;
  const readCountBeforeInvalid = f.reads.length;

  for (const badQuery of [
    { state: "all" as const, q: "foo OR bar" },
    { state: "all" as const, q: "foo*" },
    { state: "all" as const, q: "-negated" },
    { state: "all" as const, q: "title:foo" },
    { state: "all" as const, q: "\u0000" },
    { state: "all" as const, q: "a".repeat(257) },
  ]) {
    await controller.setQuery(badQuery);
    assert.equal(f.reads.length, readCountBeforeInvalid);
    assert.equal(f.latest().history.status, "invalid-query");
    assert.equal(f.latest().history.errorReason, "invalid_history_query");
    assert.deepEqual(f.latest().history.rows, []);
    assert.deepEqual(f.latest().live.map(row => row.id), ["live-one"]);
    assert.equal(f.latest().selection, exactSelection);
  }

  await controller.setQuery({ state: "all", harness: "h".repeat(4097) });
  assert.equal(f.reads.length, readCountBeforeInvalid);
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.latest().history.errorReason, "history_too_large");
  const updatesAfterOversized = f.updates.length;
  await controller.setQuery({ state: "all", harness: "h".repeat(4097) });
  assert.equal(f.updates.length, updatesAfterOversized);

  // Server FTS5 tokenizer rejections (e.g. >8 unicode61 tokens or punctuation-only queries) reach the server and report invalid-query.
  for (const [serverRejected, expectedRoute] of [
    ["a-b-c-d-e-f-g-h-i", "/sessions/history?limit=50&state=closed&q=a-b-c-d-e-f-g-h-i"],
    ["...", "/sessions/history?limit=50&state=closed&q=..."],
  ]) {
    const countBefore = f.reads.length;
    const req = controller.setQuery({ state: "closed", q: serverRejected });
    assert.equal(f.reads.length, countBefore + 1);
    assert.equal(f.reads.at(-1)!.route, expectedRoute);
    f.reads.at(-1)!.settle(Response.json({ reasonCode: "invalid_history_query" }, { status: 400 }));
    await req;
    assert.equal(f.latest().history.status, "invalid-query");
    assert.equal(f.latest().history.errorReason, "invalid_history_query");
    assert.deepEqual(f.latest().history.rows, []);
  }

  const serverTooLarge = controller.setQuery({ state: "closed", q: "large" });
  f.reads.at(-1)!.settle(Response.json({ reasonCode: "history_too_large" }, { status: 413 }));
  await serverTooLarge;
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.latest().history.errorReason, "history_too_large");

  const serverUnavailable = controller.setQuery({ state: "closed", q: "outage" });
  f.reads.at(-1)!.settle(Response.json({ reasonCode: "history_unavailable" }, { status: 503 }));
  await serverUnavailable;
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.latest().history.errorReason, "history_unavailable");

  const recovered = controller.setQuery({ state: "closed", q: "ok" });
  f.reads.at(-1)!.settle(Response.json(page(["recovered"])));
  await recovered;
  assert.equal(f.latest().history.status, "ready");
  assert.equal(f.latest().history.errorReason, undefined);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["recovered"]);
  assert.equal(f.latest().selection, exactSelection);
  controller.dispose();
});

test("REST fallback polls the active filter, rejects stale fallback pages, and keeps live active on history 503", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["initial"])));
  await settle();

  const archived = controller.setQuery({ state: "archived", q: "fix" });
  f.reads[1].settle(Response.json(page(["archived-stream"])));
  await archived;

  f.sockets[0].onclose?.();
  assert.equal(f.reads[2].route, "/sessions/live");
  f.reads[2].settle(Response.json({ rows: [{ ...summary("fallback-live", "active"), lifecyclePhase: "active" }] }));
  await settle();
  const fallbackArchivedRead = f.reads[3];
  assert.equal(fallbackArchivedRead.route, "/sessions/history?limit=50&state=archived&q=fix");

  const switchedToClosed = controller.setQuery({ state: "closed" });
  // Live transport is already healthy. Replace the history read immediately.
  assert.equal(fallbackArchivedRead.signal.aborted, true);
  assert.equal(f.reads.length, 5);

  fallbackArchivedRead.settle(Response.json(page(["stale-archived-fallback"], "stale_cursor", "8")));
  await settle();
  // A late archived page cannot overwrite the closed query or live rows.
  assert.deepEqual(f.latest().live.map(row => row.id), ["fallback-live"]);
  assert.equal(f.reads[4].route, "/sessions/history?limit=50&state=closed");
  f.reads[4].settle(Response.json(page(["closed-fallback"], null, "8")));
  await switchedToClosed;
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["closed-fallback"]);
  assert.equal(f.latest().source, "rest");

  f.runTimer(2_000);
  assert.equal(f.reads[5].route, "/sessions/live");
  f.reads[5].settle(Response.json({ rows: [{ ...summary("live-during-503", "active"), lifecyclePhase: "active" }] }));
  await settle();
  assert.equal(f.reads[6].route, "/sessions/history?limit=50&state=closed");
  f.reads[6].settle(Response.json({ reasonCode: "history_unavailable" }, { status: 503 }));
  await settle();
  assert.equal(f.latest().source, "rest");
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-during-503"]);
  assert.equal(f.latest().history.status, "unavailable");
  assert.equal(f.latest().history.errorReason, "history_unavailable");

  await controller.setQuery({ state: "active" });
  f.runTimer(2_000);
  const activeLiveRead = f.reads.at(-1)!;
  assert.equal(activeLiveRead.route, "/sessions/live");
  const readsBeforeActiveLive = f.reads.length;
  activeLiveRead.settle(Response.json({ rows: [{ ...summary("live-only-fallback", "active"), lifecyclePhase: "active" }] }));
  await settle();
  assert.equal(f.reads.length, readsBeforeActiveLive);
  assert.equal(f.latest().source, "rest");
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-only-fallback"]);
  assert.equal(f.latest().history.status, "ready");

  // Server-rejected 400 invalid_history_query during REST fallback must not re-poll /sessions/history every 2s.
  const rejectedFallbackQuery = controller.setQuery({ state: "all", q: "edge" });
  const rejectedHead = f.reads.at(-1)!;
  assert.equal(rejectedHead.route, "/sessions/history?limit=50&q=edge");
  rejectedHead.settle(Response.json({ reasonCode: "invalid_history_query" }, { status: 400 }));
  await rejectedFallbackQuery;
  assert.equal(f.latest().history.status, "invalid-query");

  f.runTimer(2_000);
  const nextPollLive = f.reads.at(-1)!;
  assert.equal(nextPollLive.route, "/sessions/live");
  const readsAtPollLive = f.reads.length;
  nextPollLive.settle(Response.json({ rows: [{ ...summary("edge-live", "active"), lifecyclePhase: "active", title: "edge" }] }));
  await settle();
  assert.equal(f.reads.length, readsAtPollLive);
  assert.equal(f.latest().history.status, "invalid-query");
  assert.deepEqual(f.latest().live.map(row => row.id), ["edge-live"]);
  controller.dispose();
});

test("initialQuery applies on startup without flashing default unfiltered history", async () => {
  const reads: Array<{ route: string; settle(response: Response): void }> = [];
  const sockets: Array<{ onmessage: ((event: { data: string }) => void) | null; onclose: (() => void) | null; onerror: (() => void) | null; close(): void }> = [];
  const updates: PagedSessionsSnapshot[] = [];
  const controller = createPagedSessionsController({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    initialQuery: { state: "archived", branch: "release/v1" },
    onChange: snapshot => updates.push(snapshot),
    createSocket() {
      const socket = { onmessage: null, onclose: null, onerror: null, close() {} };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch(url) {
      const path = new URL(url);
      return new Promise(resolve => reads.push({ route: path.pathname + path.search, settle: resolve }));
    },
    scheduler: { set: () => 1, clear: () => {} },
  })!;
  assert.deepEqual(updates.at(-1)?.query, { state: "archived", branch: "release/v1" });
  sockets[0].onmessage?.({
    data: JSON.stringify({
      version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
      changed: [{ ...summary("live-rel", "active"), lifecyclePhase: "active", branch: "release/v1" }], removed: [],
    }),
  });
  assert.equal(reads.length, 1);
  assert.equal(reads[0].route, "/sessions/history?limit=50&state=archived&branch=release%2Fv1");
  reads[0].settle(Response.json(page(["arch-rel"])));
  await settle();
  assert.deepEqual(updates.at(-1)?.history.rows.map(row => row.id), ["arch-rel"]);
  assert.deepEqual(updates.at(-1)?.live.map(row => row.id), ["live-rel"]);
  controller.dispose();
});

test("exact-row action preconditions bind live, history, and off-page selection and reject stale or unloaded targets", async () => {
  const f = harness();
  const controller = f.start()!;
  // While connecting (not yet live), preconditions fail closed.
  assert.equal(controller.getActionPrecondition("live-1"), null);

  f.initial(0, "live-1");
  f.reads[0].settle(Response.json({
    rows: [{ ...summary("history-0", "closed"), organizationRevision: "2" }, ...rows(1, 49).map(id => summary(id))],
    cursor: "cursor_1",
    hasMore: true,
    generation: "7",
  }));
  await settle();

  const selecting = controller.selectSession({ id: "off-page-1", createdAt });
  f.reads[1].settle(Response.json({
    ...detail("off-page-1"),
    organization: { state: "archived", revision: "5" },
  }));
  await selecting;

  const livePre = controller.getActionPrecondition("live-1");
  const histPre = controller.getActionPrecondition("history-0");
  const offPagePre = controller.getActionPrecondition("off-page-1");
  assert.ok(livePre && histPre && offPagePre);
  assert.equal(livePre.organizationRevision, "0");
  assert.equal(histPre.organizationRevision, "2");
  assert.equal(offPagePre.organizationRevision, "5");
  assert.equal(offPagePre.state, "archived");
  assert.equal(controller.getActionPrecondition("unloaded-row"), null);
  assert.equal(controller.isActionPreconditionCurrent(livePre), true);
  assert.equal(controller.isActionPreconditionCurrent(histPre), true);
  assert.equal(controller.isActionPreconditionCurrent(offPagePre), true);
  assert.equal(controller.isActionPreconditionCurrent({ ...livePre, token: "tampered" }), false);

  // Stream bump invalidates the prior live precondition and fails closed before dispatch.
  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    changed: [{ ...summary("live-1", "active"), organizationRevision: "1", lifecyclePhase: "active" }],
    removed: [],
  });
  assert.equal(controller.isActionPreconditionCurrent(livePre), false);
  await assert.rejects(() => controller.runSessionAction(livePre, "close"), /stale/i);
  assert.equal(f.actions.length, 0);

  // Evict history-0 out of the 200-row rolling window; it becomes unloaded (not deleted), while off-page selection stays actionable.
  for (let i = 1; i <= 4; i++) {
    const load = controller.loadOlder();
    f.reads.at(-1)!.settle(Response.json(page(rows(50 * i), `cursor_${i + 1}`)));
    await load;
  }
  assert.equal(controller.getActionPrecondition("history-0"), null);
  assert.equal(controller.isActionPreconditionCurrent(histPre), false);
  await assert.rejects(() => controller.runSessionAction(histPre, "archive"), /stale/i);
  assert.equal(f.actions.length, 0);
  assert.deepEqual(f.disposedTerminals, []);
  assert.equal(controller.isActionPreconditionCurrent(offPagePre), true);

  // Disconnecting transport fails closed on preconditions even while stale rows stay displayed.
  f.sockets[0].onclose?.();
  assert.equal(controller.getActionPrecondition("live-1"), null);
  assert.equal(controller.getActionPrecondition("off-page-1"), null);
  assert.equal(controller.isActionPreconditionCurrent(offPagePre), false);
  await assert.rejects(() => controller.runSessionAction(offPagePre, "restore"), /stale/i);
  assert.equal(f.actions.length, 0);

  // When both live and selection hold the same ID, prefer the highest decimal organizationRevision, and fail closed if createdAt disagrees.
  f.runTimer(1_000);
  f.receive(1, {
    version: 2, instance: "reconnected", reset: true, sequence: 0, history_changed: "8",
    changed: [{ ...summary("live-1", "active"), organizationRevision: "10", lifecyclePhase: "active" }],
    removed: [],
  });
  f.reads.at(-1)!.settle(Response.json(page(["history-new"], null, "8")));
  await settle();
  const selectLive = controller.selectSession({ id: "live-1", createdAt });
  f.reads.at(-1)!.settle(Response.json({
    ...detail("live-1"),
    organization: { state: "active", revision: "9" },
  }));
  await selectLive;
  assert.equal(controller.getActionPrecondition("live-1")?.organizationRevision, "10");

  const mismatchedLive = controller.selectSession({ id: "live-1" });
  f.reads.at(-1)!.settle(Response.json({
    ...detail("live-1", "2026-02-02T00:00:00Z"),
    organization: { state: "active", revision: "11" },
  }));
  await mismatchedLive;
  assert.equal(controller.getActionPrecondition("live-1"), null);

  // Equal organizationRevision with conflicting non-live states fails closed.
  const selectConflict = controller.selectSession({ id: "history-new", createdAt });
  f.reads.at(-1)!.settle(Response.json({
    ...detail("history-new"),
    organization: { state: "archived", revision: "0" },
  }));
  await selectConflict;
  assert.equal(controller.getActionPrecondition("history-new"), null);
  controller.dispose();
});

test("pending actions survive page refreshes and filter changes, enforce single-flight, and refresh state without hijacking selection", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "live-1");
  f.reads[0].settle(Response.json(page(["hist-1", "hist-2"])));
  await settle();

  const selecting = controller.selectSession({ id: "other-selected", createdAt });
  f.reads[1].settle(Response.json(detail("other-selected")));
  await selecting;
  const exactOther = f.latest().selection;

  const histPre = controller.getActionPrecondition("hist-1")!;
  const archiving = controller.runSessionAction(histPre, "archive");
  assert.equal(f.actions.length, 1);
  assert.deepEqual(f.actions[0].request, {
    origin: "http://127.0.0.1:1234",
    id: "hist-1",
    createdAt,
    organizationRevision: "0",
    state: "closed",
    action: "archive",
    // The details of another session are open, so its token is unknown.
    token: null,
  });
  assert.equal(f.latest().pendingActions["hist-1"]?.action, "archive");

  // Single-flight: duplicate action and conflicting resume on same session are rejected.
  await assert.rejects(() => controller.runSessionAction(histPre, "archive"), /already running/i);
  await assert.rejects(() => controller.runResumeSession({ id: "hist-1", createdAt }), /already running/i);
  assert.equal(f.actions.length, 1);
  assert.equal(f.resumes.length, 0);

  // Page invalidation and filter change preserve pendingActions["hist-1"].
  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    history_changed: "8", changed: [], removed: [],
  });
  f.reads.at(-1)!.settle(Response.json(page(["hist-2"], null, "8")));
  await settle();
  assert.equal(f.latest().pendingActions["hist-1"]?.action, "archive");

  const switched = controller.setQuery({ state: "archived" });
  f.reads.at(-1)!.settle(Response.json(page([], null, "8")));
  await switched;
  assert.equal(f.latest().pendingActions["hist-1"]?.action, "archive");

  // Settle action: refreshes history, clears pendingActions, preserves unrelated selection.
  f.actions[0].resolve();
  await settle();
  assert.equal(f.reads.at(-1)!.route, "/sessions/history?limit=50&state=archived");
  f.reads.at(-1)!.settle(Response.json(page(["hist-1"], null, "9")));
  await archiving;
  assert.equal(f.latest().pendingActions["hist-1"], undefined);
  assert.equal(f.latest().selection, exactOther);

  // Off-page selected session action refreshes exact detail when selection stays on that ID.
  const selOff = controller.selectSession({ id: "off-page-sel", createdAt });
  f.reads.at(-1)!.settle(Response.json({
    ...detail("off-page-sel"),
    organization: { state: "archived", revision: "3" },
  }));
  await selOff;
  const offPre = controller.getActionPrecondition("off-page-sel")!;
  const restoring = controller.runSessionAction(offPre, "restore");
  f.actions[1].resolve();
  await settle();
  const refreshReads = f.reads.slice(-2);
  const histRefresh = refreshReads.find(r => r.route.startsWith("/sessions/history"))!;
  const detailRefresh = refreshReads.find(r => r.route === "/sessions/off-page-sel")!;
  histRefresh.settle(Response.json(page([], null, "10")));
  detailRefresh.settle(Response.json({
    ...detail("off-page-sel"),
    organization: { state: "closed", revision: "4" },
  }));
  await restoring;
  assert.equal(controller.getActionPrecondition("off-page-sel")?.state, "closed");
  assert.equal(controller.getActionPrecondition("off-page-sel")?.organizationRevision, "4");

  // If user switches selection while an action on the old selection is in flight, settlement must not overwrite the new selection.
  const reArchiving = controller.runSessionAction(controller.getActionPrecondition("off-page-sel")!, "archive");
  const pickNew = controller.selectSession({ id: "user-picked", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("user-picked")));
  await pickNew;
  const userPickedSelection = f.latest().selection;
  f.actions[2].resolve();
  await settle();
  assert.equal(f.reads.at(-1)!.route, "/sessions/history?limit=50&state=archived");
  f.reads.at(-1)!.settle(Response.json(page(["off-page-sel"], null, "11")));
  await reArchiving;
  assert.equal(f.latest().selection, userPickedSelection);
  controller.dispose();
});

test("confirmed delete disposes terminal and clears matching selection; failed delete never treats unloaded rows as deleted", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "live-1");
  f.reads[0].settle(Response.json(page(["del-selected", "fail-unselected", "partial-selected", "still-selected"])));
  await settle();

  // Case A: Confirmed delete on selected row clears selection to null (never auto-selecting another row) and disposes terminal.
  const selectA = controller.selectSession({ id: "del-selected", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("del-selected")));
  await selectA;
  const delPreA = controller.getActionPrecondition("del-selected")!;
  const deletingA = controller.runSessionAction(delPreA, "delete");
  f.actions[0].resolve();
  await settle();
  assert.deepEqual(f.disposedTerminals, ["del-selected"]);
  assert.equal(f.latest().selection, null);
  assert.equal(f.latest().history.rows.some(r => r.id === "del-selected"), false);
  f.reads.at(-1)!.settle(Response.json(page(["fail-unselected", "partial-selected", "still-selected"], null, "8")));
  await deletingA;
  assert.equal(f.latest().selection, null);

  // Case B: Failed delete on unselected row that is absent from refreshed page does NOT dispose terminal.
  const delPreB = controller.getActionPrecondition("fail-unselected")!;
  const deletingB = controller.runSessionAction(delPreB, "delete");
  f.actions[1].reject(new Error("Storage busy"));
  await settle();
  // Refreshed page omits fail-unselected (e.g. pushed off-page); absence is unloaded, not deleted.
  f.reads.at(-1)!.settle(Response.json(page(["partial-selected", "still-selected"], "next_cursor", "9")));
  await assert.rejects(() => deletingB, /Storage busy/);
  assert.deepEqual(f.disposedTerminals, ["del-selected"]);
  assert.equal(f.latest().pendingActions["fail-unselected"], undefined);

  // Case C: Failed delete on selected row where exact GET /sessions/:id returns 404 session_not_found confirms deletion.
  const selectC = controller.selectSession({ id: "partial-selected", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("partial-selected")));
  await selectC;
  const delPreC = controller.getActionPrecondition("partial-selected")!;
  const deletingC = controller.runSessionAction(delPreC, "delete");
  f.actions[2].reject(new Error("Connection reset"));
  await settle();
  const cReads = f.reads.slice(-2);
  cReads.find(r => r.route.startsWith("/sessions/history"))!.settle(Response.json(page(["still-selected"], null, "10")));
  cReads.find(r => r.route === "/sessions/partial-selected")!.settle(Response.json({ reasonCode: "session_not_found" }, { status: 404 }));
  await assert.rejects(() => deletingC, /Connection reset/);
  assert.equal(f.latest().selection?.status, "not-found");
  assert.deepEqual(f.disposedTerminals, ["del-selected", "partial-selected"]);

  // Case D: Failed delete on selected row where exact GET /sessions/:id still returns 200 preserves selection and terminal.
  const selectD = controller.selectSession({ id: "still-selected", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("still-selected")));
  await selectD;
  const delPreD = controller.getActionPrecondition("still-selected")!;
  const deletingD = controller.runSessionAction(delPreD, "delete");
  f.actions[3].reject(new Error("Permission denied"));
  await settle();
  const dReads = f.reads.slice(-2);
  dReads.find(r => r.route.startsWith("/sessions/history"))!.settle(Response.json(page(["still-selected"], null, "11")));
  dReads.find(r => r.route === "/sessions/still-selected")!.settle(Response.json(detail("still-selected")));
  await assert.rejects(() => deletingD, /Permission denied/);
  assert.equal(f.latest().selection?.status, "ready");
  assert.deepEqual(f.disposedTerminals, ["del-selected", "partial-selected"]);
  controller.dispose();
});

test("pending resumes survive refreshes, get superseded by sessionAction, and ignore late settlement after dispose", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "live-1");
  f.reads[0].settle(Response.json(page(["hist-1", "hist-2"])));
  await settle();

  const resuming1 = controller.runResumeSession({ id: "hist-1", createdAt });
  assert.deepEqual(f.disposedTerminals, ["hist-1"]);
  assert.equal(f.resumes.length, 1);
  assert.deepEqual(f.latest().pendingResumes["hist-1"], { id: "hist-1", createdAt });

  // Duplicate resume on same session is a no-op.
  await controller.runResumeSession({ id: "hist-1", createdAt });
  assert.equal(f.resumes.length, 1);

  // Page refresh preserves pendingResumes.
  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    history_changed: "8", changed: [], removed: [],
  });
  f.reads.at(-1)!.settle(Response.json(page(["hist-1", "hist-2"], null, "8")));
  await settle();
  assert.deepEqual(f.latest().pendingResumes["hist-1"], { id: "hist-1", createdAt });

  // Conflicting sessionAction supersedes the in-flight resume and clears pendingResumes immediately.
  const hist1Pre = controller.getActionPrecondition("hist-1")!;
  const archiving1 = controller.runSessionAction(hist1Pre, "archive");
  assert.equal(f.latest().pendingResumes["hist-1"], undefined);
  f.actions[0].resolve();
  await settle();
  f.reads.at(-1)!.settle(Response.json(page(["hist-2"], null, "9")));
  await archiving1;
  assert.equal(f.latest().pendingResumes["hist-1"], undefined);

  // A new resume can start for hist-1 even before the abandoned superseded promise settles.
  const retryResume = controller.runResumeSession({ id: "hist-1", createdAt });
  assert.equal(f.resumes.length, 2);
  assert.deepEqual(f.latest().pendingResumes["hist-1"], { id: "hist-1", createdAt });

  const readsBeforeLateResume = f.reads.length;
  f.resumes[0].resolve();
  await resuming1;
  assert.equal(f.reads.length, readsBeforeLateResume);
  assert.deepEqual(f.latest().pendingResumes["hist-1"], { id: "hist-1", createdAt });

  f.resumes[1].resolve();
  await settle();
  f.reads.at(-1)!.settle(Response.json(page(["hist-2"], null, "10")));
  await retryResume;
  assert.equal(f.latest().pendingResumes["hist-1"], undefined);

  // Normal resume on selected row refreshes history and exact detail without changing selection.
  const sel2 = controller.selectSession({ id: "hist-2", createdAt });
  f.reads.at(-1)!.settle(Response.json(detail("hist-2")));
  await sel2;
  const resuming2 = controller.runResumeSession({ id: "hist-2", createdAt });
  f.resumes[2].resolve();
  await settle();
  const r2Reads = f.reads.slice(-2);
  r2Reads.find(r => r.route.startsWith("/sessions/history"))!.settle(Response.json(page([], null, "11")));
  r2Reads.find(r => r.route === "/sessions/hist-2")!.settle(Response.json({
    ...detail("hist-2"),
    organization: { state: "active", revision: "1" },
  }));
  await resuming2;
  assert.equal(f.latest().selection?.id, "hist-2");
  assert.equal(f.latest().pendingResumes["hist-2"], undefined);

  // Pending resumes store __proto__ safely as an own property.
  const protoResume = controller.runResumeSession({ id: "__proto__", createdAt });
  assert.equal(Object.hasOwn(f.latest().pendingResumes, "__proto__"), true);
  f.resumes[3].resolve();
  await settle();
  f.reads.at(-1)!.settle(Response.json(page([], null, "12")));
  await protoResume;
  assert.equal(Object.hasOwn(f.latest().pendingResumes, "__proto__"), false);

  // Dispose ignores late action/resume settlements completely.
  const livePre = controller.getActionPrecondition("live-1")!;
  const danglingAction = controller.runSessionAction(livePre, "delete");
  const danglingResume = controller.runResumeSession({ id: "other-resume", createdAt });
  const updatesBeforeDispose = f.updates.length;
  const readsBeforeDispose = f.reads.length;
  const disposedBefore = f.disposedTerminals.length;
  controller.dispose();
  f.actions[1].resolve();
  f.resumes[4].reject(new Error("late failure"));
  await danglingAction;
  await danglingResume;
  assert.equal(f.updates.length, updatesBeforeDispose);
  assert.equal(f.reads.length, readsBeforeDispose);
  assert.equal(f.disposedTerminals.length, disposedBefore);
});

test("synchronous callback failure during resume unwinds pendingResumes instead of wedging the session", async () => {
  const updates: PagedSessionsSnapshot[] = [];
  let shouldThrow = true;
  let resumeCalls = 0;
  const controller = createPagedSessionsController({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onChange: snapshot => updates.push(snapshot),
    onTerminalDispose() {
      if (shouldThrow) throw new Error("dispose hook boom");
    },
    executeResume() {
      resumeCalls += 1;
      return Promise.resolve();
    },
    createSocket: () => ({ onmessage: null, onclose: null, onerror: null, close() {} }) as unknown as WebSocket,
    fetch: () => new Promise(() => {}),
    scheduler: { set: () => 1, clear: () => {} },
  })!;
  await assert.rejects(() => controller.runResumeSession({ id: "wedged-check", createdAt }), /dispose hook boom/);
  assert.equal(updates.at(-1)?.pendingResumes["wedged-check"], undefined);
  assert.equal(resumeCalls, 0);

  shouldThrow = false;
  await controller.runResumeSession({ id: "wedged-check", createdAt });
  assert.equal(resumeCalls, 1);
  assert.equal(updates.at(-1)?.pendingResumes["wedged-check"], undefined);
  controller.dispose();
});

test("confirmed delete reconciles only the deleted creation identity and preserves replacement sessions", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial(0, "reused-id");
  f.reads[0].settle(Response.json(page(["other"])));
  await settle();
  await controller.setQuery({ state: "active" });

  const oldPre = controller.getActionPrecondition("reused-id")!;
  const deleting = controller.runSessionAction(oldPre, "delete");
  assert.equal(f.actions.length, 1);

  // Replacement session with the same ID and newer createdAt arrives while the old delete is in flight.
  const newerCreatedAt = "2026-02-01T00:00:00Z";
  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    changed: [{ ...summary("reused-id", "active"), createdAt: newerCreatedAt, lifecyclePhase: "active" }],
    removed: [],
  });
  assert.equal(f.latest().live[0]?.createdAt, newerCreatedAt);

  f.actions[0].resolve();
  await deleting;
  assert.deepEqual(f.disposedTerminals, []);
  assert.equal(f.latest().live.length, 1);
  assert.equal(f.latest().live[0]?.id, "reused-id");
  assert.equal(f.latest().live[0]?.createdAt, newerCreatedAt);
  controller.dispose();
});

test("synchronous dispose inside onChange or onTerminalDispose prevents executor dispatch", async () => {
  let actionCalls = 0;
  let resumeCalls = 0;
  let disposeOnPendingAction = false;
  let controllerA!: NonNullable<ReturnType<typeof createPagedSessionsController>>;
  const socketsA: Array<{ onmessage: ((e: { data: string }) => void) | null; onclose: (() => void) | null; onerror: (() => void) | null; close(): void }> = [];
  controllerA = createPagedSessionsController({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onChange(snapshot) {
      if (disposeOnPendingAction && snapshot.pendingActions["live-a"]) {
        controllerA.dispose();
      }
    },
    executeAction() {
      actionCalls += 1;
      return Promise.resolve();
    },
    createSocket() {
      const socket = { onmessage: null, onclose: null, onerror: null, close() {} };
      socketsA.push(socket);
      return socket as unknown as WebSocket;
    },
    fetch: () => new Promise(() => {}),
    scheduler: { set: () => 1, clear: () => {} },
  })!;
  socketsA[0].onmessage?.({
    data: JSON.stringify({
      version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
      changed: [{ ...summary("live-a", "active"), lifecyclePhase: "active" }], removed: [],
    }),
  });
  const preA = controllerA.getActionPrecondition("live-a")!;
  disposeOnPendingAction = true;
  await controllerA.runSessionAction(preA, "delete");
  assert.equal(actionCalls, 0);

  let controllerB!: NonNullable<ReturnType<typeof createPagedSessionsController>>;
  controllerB = createPagedSessionsController({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onChange() {},
    onTerminalDispose() {
      controllerB.dispose();
    },
    executeResume() {
      resumeCalls += 1;
      return Promise.resolve();
    },
    createSocket: () => ({ onmessage: null, onclose: null, onerror: null, close() {} }) as unknown as WebSocket,
    fetch: () => new Promise(() => {}),
    scheduler: { set: () => 1, clear: () => {} },
  })!;
  await controllerB.runResumeSession({ id: "resume-b", createdAt });
  assert.equal(resumeCalls, 0);

  let disposeOnPendingResume = false;
  let controllerC!: NonNullable<ReturnType<typeof createPagedSessionsController>>;
  controllerC = createPagedSessionsController({
    binding: { backendUrl: "http://127.0.0.1:1234", workspaceIdentity: "/workspace", sessionReadProtocol: 2 },
    onChange(snapshot) {
      if (disposeOnPendingResume && snapshot.pendingResumes["resume-c"]) {
        controllerC.dispose();
      }
    },
    executeResume() {
      resumeCalls += 1;
      return Promise.resolve();
    },
    createSocket: () => ({ onmessage: null, onclose: null, onerror: null, close() {} }) as unknown as WebSocket,
    fetch: () => new Promise(() => {}),
    scheduler: { set: () => 1, clear: () => {} },
  })!;
  disposeOnPendingResume = true;
  await controllerC.runResumeSession({ id: "resume-c", createdAt });
  assert.equal(resumeCalls, 0);
});

test("selected detail preserves recorded historical facts separately from current resource availability", async () => {
  const f = harness();
  const controller = f.start()!;
  const selecting = controller.selectSession({ id: "historical-detail", createdAt });
  f.reads[0].settle(Response.json({
    ...detail("historical-detail"),
    recorded: {
      repository: "/fixture/repo",
      branch: "recorded-branch",
      worktreeRoot: "/fixture/repo",
      harness: "codex",
      model: "gpt-5",
      summary: "Completed summary",
      outcome: "ended",
      createdAt,
      lastActivityAt: "2026-01-01T00:05:00Z",
      nativeId: "codex-native-123",
    },
    availability: {
      worktree: "available",
      plan: "missing",
      replay: "unavailable",
      nativeResume: "unsupported",
      currentBranch: "current-branch",
    },
  }));
  await selecting;
  const selection = f.latest().selection;
  assert.equal(selection?.status, "ready");
  if (selection?.status === "ready") {
    assert.equal(selection.detail.recorded?.branch, "recorded-branch");
    assert.equal(selection.detail.recorded?.nativeId, "codex-native-123");
    assert.equal(selection.detail.availability.worktree, "available");
    assert.equal(selection.detail.availability.plan, "missing");
    assert.equal(selection.detail.availability.replay, "unavailable");
    assert.equal(selection.detail.availability.nativeResume, "unsupported");
    assert.equal(selection.detail.availability.currentBranch, "current-branch");
  }

  // An empty recorded lastActivityAt string is valid in canonical storage and must remain readable.
  const emptyActivity = controller.selectSession({ id: "empty-activity", createdAt });
  f.reads[1].settle(Response.json({
    ...detail("empty-activity"),
    recorded: {
      repository: null,
      branch: null,
      worktreeRoot: null,
      harness: "codex",
      model: "",
      summary: null,
      outcome: null,
      createdAt,
      lastActivityAt: "",
      nativeId: null,
    },
  }));
  await emptyActivity;
  const emptySelection = f.latest().selection;
  assert.equal(emptySelection?.status, "ready");
  if (emptySelection?.status === "ready") {
    assert.equal(emptySelection.detail.recorded?.lastActivityAt, "");
  }
  controller.dispose();
});

test("detail read preserves typed detail error reasons and failed mutations record actionable storage errors without pretending success", async () => {
  const f = harness();
  const controller = f.start()!;
  let settledReadIndex = 0;
  const settlePendingReads = () => {
    while (settledReadIndex < f.reads.length) {
      const pending = f.reads[settledReadIndex++];
      if (pending.route.startsWith("/sessions/history")) pending.settle(Response.json(page(["closed-1"])));
      else if (pending.route.startsWith("/sessions/")) pending.settle(Response.json(detail("closed-1")));
    }
  };
  f.receive(0, {
    version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
    changed: [{ ...summary("live-1", "active"), lifecyclePhase: "active" }], removed: [],
  });
  settlePendingReads();
  await settle();

  // Typed detail errors: 400, 413, and 503 preserve exact reasonCode; non-JSON error falls back without errorReason.
  const invalidId = controller.selectSession({ id: "closed-1", createdAt });
  f.reads[settledReadIndex++].settle(Response.json({ reasonCode: "invalid_session_id" }, { status: 400 }));
  await invalidId;
  assert.deepEqual(f.latest().selection, {
    id: "closed-1",
    createdAt,
    status: "unavailable",
    errorReason: "invalid_session_id",
  });

  const nonJson503 = controller.selectSession({ id: "closed-1", createdAt });
  f.reads[settledReadIndex++].settle(new Response("upstream gateway error", { status: 503 }));
  await nonJson503;
  assert.deepEqual(f.latest().selection, {
    id: "closed-1",
    createdAt,
    status: "unavailable",
  });

  const tooLarge = controller.selectSession({ id: "closed-1", createdAt });
  f.reads[settledReadIndex++].settle(Response.json({ reasonCode: "session_detail_too_large" }, { status: 413 }));
  await tooLarge;
  assert.deepEqual(f.latest().selection, {
    id: "closed-1",
    createdAt,
    status: "unavailable",
    errorReason: "session_detail_too_large",
  });

  const unavailable = controller.selectSession({ id: "closed-1", createdAt });
  f.reads[settledReadIndex++].settle(Response.json({ reasonCode: "session_detail_unavailable" }, { status: 503 }));
  await unavailable;
  assert.deepEqual(f.latest().selection, {
    id: "closed-1",
    createdAt,
    status: "unavailable",
    errorReason: "session_detail_unavailable",
  });

  // Failed mutation records lastMutationError without removing rows or claiming saved.
  const pre = controller.getActionPrecondition("closed-1")!;
  const conflictRun = controller.runSessionAction(pre, "archive");
  f.actions.at(-1)!.reject(Object.assign(new Error("Stale revision"), { status: 409, reasonCode: "conflict" }));
  await settle();
  settlePendingReads();
  await assert.rejects(() => conflictRun);
  assert.equal(f.latest().lastMutationError?.id, "closed-1");
  assert.equal(f.latest().lastMutationError?.operation, "archive");
  assert.equal(f.latest().lastMutationError?.notice.category, "conflict");
  assert.deepEqual(f.latest().live.map(row => row.id), ["live-1"]);
  assert.deepEqual(f.latest().history.rows.map(row => row.id), ["closed-1"]);

  // Explicit clear removes the banner.
  controller.clearMutationError();
  assert.equal(f.latest().lastMutationError, null);

  // Disk-full failure records non-retryable disk-full notice, then a subsequent successful action clears it.
  const pre2 = controller.getActionPrecondition("closed-1")!;
  const failing = controller.runSessionAction(pre2, "archive");
  f.actions.at(-1)!.reject(Object.assign(new Error("Disk full"), { status: 507, reasonCode: "disk_full" }));
  await settle();
  settlePendingReads();
  await assert.rejects(() => failing);
  assert.equal(f.latest().lastMutationError?.notice.category, "disk-full");
  assert.equal(f.latest().lastMutationError?.notice.retryable, false);

  // Cross-session isolation: success on live-1 does not clear closed-1's recorded error.
  const livePre = controller.getActionPrecondition("live-1")!;
  const liveOk = controller.runSessionAction(livePre, "favorite");
  f.actions.at(-1)!.resolve({ ok: true });
  await settle();
  settlePendingReads();
  await liveOk;
  assert.equal(f.latest().lastMutationError?.id, "closed-1");
  assert.equal(f.latest().lastMutationError?.notice.category, "disk-full");

  const pre3 = controller.getActionPrecondition("closed-1")!;
  const succeeding = controller.runSessionAction(pre3, "archive");
  f.actions.at(-1)!.resolve({ ok: true });
  await settle();
  settlePendingReads();
  await succeeding;
  assert.equal(f.latest().lastMutationError, null);

  // Failed resume records corrupt storage error without clearing live rows, then clears on success.
  const failingResume = controller.runResumeSession({ id: "closed-1", createdAt });
  f.resumes.at(-1)!.reject(Object.assign(new Error("Corrupt"), { status: 503, reasonCode: "storage_corrupt" }));
  await settle();
  settlePendingReads();
  await assert.rejects(() => failingResume);
  assert.equal(f.latest().lastMutationError?.operation, "resume");
  assert.equal(f.latest().lastMutationError?.notice.category, "corrupt");
  assert.equal(f.latest().lastMutationError?.notice.retryable, false);

  const okResume = controller.runResumeSession({ id: "closed-1", createdAt });
  f.resumes.at(-1)!.resolve({ ok: true });
  await settle();
  settlePendingReads();
  await okResume;
  assert.equal(f.latest().lastMutationError, null);
  controller.dispose();
});

test("controller enters terminal protocol-error state on 426 upgrade-required or 409 protocol-mismatch and stops further reads", async () => {
  const f = harness();
  const controller = f.start()!;
  f.receive(0, {
    version: 2, instance: "opening", reset: true, sequence: 0, history_changed: "7",
    changed: [{ ...summary("live-1", "active"), lifecyclePhase: "active" }], removed: [],
  });
  assert.equal(f.reads[0].route, "/sessions/history?limit=50");
  f.reads[0].settle(new Response(
    JSON.stringify({
      reasonCode: "session_read_protocol_upgrade_required",
      requiredProtocol: 2,
      supportedProtocols: [2],
    }),
    { status: 426, headers: { "Content-Type": "application/json", Upgrade: "orkworks-session-read/2" } },
  ));
  await settle();

  const snap = f.latest();
  assert.equal(snap.source, "protocol-error");
  assert.deepEqual(snap.protocolError, {
    kind: "upgrade-required",
    reasonCode: "session_read_protocol_upgrade_required",
    requiredProtocol: 2,
    supportedProtocols: [2],
    upgradeHeader: "orkworks-session-read/2",
  });
  assert.equal(snap.history.status, "unavailable");
  assert.equal(controller.getActionPrecondition("live-1"), null);

  // Subsequent refresh, query change (including active filter), resume, or selection must not issue new backend reads.
  const readsBefore = f.reads.length;
  await controller.refreshHistory();
  await controller.setQuery({ state: "archived" });
  await controller.setQuery({ state: "active" });
  assert.equal(f.latest().history.status, "unavailable");
  await assert.rejects(() => controller.runResumeSession({ id: "live-1", createdAt }));
  await controller.selectSession({ id: "live-1", createdAt });
  assert.equal(f.reads.length, readsBefore);
  assert.equal(f.latest().source, "protocol-error");
  controller.dispose();

  // Verify an in-flight loading selection transitions out of loading when concurrent history 426 arrives,
  // and 409 protocol-mismatch on cursor continuation terminates cleanly.
  const f1b = harness();
  const controller1b = f1b.start()!;
  f1b.receive(0, {
    version: 2, instance: "opening-1b", reset: true, sequence: 0, history_changed: "1",
    changed: [], removed: [],
  });
  const pendingSelection = controller1b.selectSession({ id: "closed-9", createdAt });
  assert.equal(f1b.latest().selection?.status, "loading");
  f1b.reads[0].settle(new Response(
    JSON.stringify({
      reasonCode: "session_read_protocol_upgrade_required",
      requiredProtocol: 2,
      supportedProtocols: [2],
    }),
    { status: 426, headers: { "Content-Type": "application/json", Upgrade: "orkworks-session-read/2" } },
  ));
  await settle();
  assert.equal(f1b.reads[1].signal.aborted, true);
  assert.equal(f1b.latest().source, "protocol-error");
  assert.deepEqual(f1b.latest().selection, { id: "closed-9", createdAt, status: "unavailable" });
  // A late detail response arriving after enterProtocolError must be discarded without reviving selection.
  f1b.reads[1].settle(Response.json(detail("closed-9")));
  await pendingSelection;
  assert.deepEqual(f1b.latest().selection, { id: "closed-9", createdAt, status: "unavailable" });
  controller1b.dispose();

  // Also verify 409 protocol-mismatch on /sessions/:id detail triggers terminal protocol-error.
  const f2 = harness();
  const controller2 = f2.start()!;
  f2.receive(0, {
    version: 2, instance: "opening-2", reset: true, sequence: 0, history_changed: "1",
    changed: [], removed: [],
  });
  f2.reads[0].settle(Response.json(page(["closed-1"], "cursor-1", "1")));
  await settle();

  const older = controller2.loadOlder();
  f2.reads[1].settle(Response.json(
    {
      reasonCode: "session_read_protocol_mismatch",
      storageFormat: 1,
      supportedProtocols: [1],
    },
    { status: 409 },
  ));
  await older;
  assert.equal(f2.latest().source, "protocol-error");
  assert.deepEqual(f2.latest().protocolError, {
    kind: "protocol-mismatch",
    reasonCode: "session_read_protocol_mismatch",
    storageFormat: 1,
    supportedProtocols: [1],
  });
  controller2.dispose();

  const f3 = harness();
  const controller3 = f3.start()!;
  f3.receive(0, {
    version: 2, instance: "opening-3", reset: true, sequence: 0, history_changed: "1",
    changed: [], removed: [],
  });
  f3.reads[0].settle(Response.json(page(["closed-1"], null, "1")));
  await settle();

  const sel = controller3.selectSession({ id: "closed-1", createdAt });
  f3.reads[1].settle(Response.json(
    {
      reasonCode: "session_read_protocol_mismatch",
      storageFormat: 1,
      supportedProtocols: [1],
    },
    { status: 409 },
  ));
  await sel;
  assert.equal(f3.latest().source, "protocol-error");
  assert.equal(f3.latest().selection?.status, "unavailable");
  controller3.dispose();
});

test("protocol rejection replaces an already-loaded session detail and every read declares protocol 2", async () => {
  const declared: Array<string | null> = [];
  const f = harness();
  const controller = f.start("/workspace", 2, init => declared.push(new Headers(init?.headers).get("x-orkworks-session-read-protocol")))!;
  f.receive(0, {
    version: 2, instance: "opening-4", reset: true, sequence: 0, history_changed: "1",
    changed: [], removed: [],
  });
  f.reads[0].settle(Response.json(page(["closed-1"], null, "1")));
  await settle();
  const selected = controller.selectSession({ id: "closed-1", createdAt });
  f.reads[1].settle(Response.json(detail("closed-1")));
  await selected;
  assert.equal(f.latest().selection?.status, "ready");

  const refresh = controller.refreshHistory();
  f.reads[2].settle(Response.json(
    { reasonCode: "session_read_protocol_upgrade_required", requiredProtocol: 2, supportedProtocols: [2] },
    { status: 426 },
  ));
  await refresh;
  await settle();
  assert.deepEqual(f.latest().selection, { id: "closed-1", createdAt, status: "unavailable" });
  assert.deepEqual(declared, ["2", "2", "2"]);
  controller.dispose();
});

test("an action carries the sidecar's token from the details, which follow changes made elsewhere", async () => {
  const f = harness();
  const controller = f.start()!;
  f.initial();
  f.reads[0].settle(Response.json(page(["old"])));
  await settle();
  const tokened = (token: string | null, state: string, revision: string) => ({
    ...detail("old"), organization: { state, revision },
    actions: { sessionState: state, sessionActionToken: token, favorited: false },
  });
  const selecting = controller.selectSession({ id: "old", createdAt });
  f.reads[1].settle(Response.json(tokened("first", "closed", "0")));
  await selecting;

  // Archived in another view: the new page shows a newer state than the details.
  f.receive(0, {
    version: 2, instance: "opening", reset: false, base: 0, sequence: 1,
    history_changed: "8", changed: [], removed: [],
  });
  f.reads[2].settle(Response.json({
    rows: [{ ...summary("old"), state: "archived", organizationRevision: "1" }], cursor: null, hasMore: false, generation: "8",
  }));
  await settle();
  assert.equal(f.reads[3].route, "/sessions/old");
  f.reads[3].settle(Response.json(tokened("second", "archived", "1")));
  await settle();

  const running = controller.runSessionAction(controller.getActionPrecondition("old")!, "restore");
  assert.equal(f.actions[0].request.token, "second");
  f.actions[0].reject(new Error("The session's worktree is in use."));
  await settle();
  for (const read of f.reads.slice(4)) {
    read.settle(Response.json(read.route.startsWith("/sessions/history") ? page(["old"], null, "8") : tokened(null, "archived", "1")));
  }
  await assert.rejects(running);
  assert.equal(f.latest().lastMutationError?.notice.message, "The session's worktree is in use.");
  controller.dispose();
});
