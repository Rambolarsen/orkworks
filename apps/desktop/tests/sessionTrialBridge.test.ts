import assert from "node:assert/strict";
import { test } from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { installSessionTrialIpc } from "../electron/sessionTrialBridge.ts";

const empty = { completed: 0, passed: 0, failed: 0, notRun: 0, missing: 0, reviewed: 0, findings: 0 };
const update = { ...empty, completed: 1, missing: 1 };
const run = crypto.randomUUID();

function fixture({ packaged = false, qualified = true, token = "desktop" } = {}) {
  const handlers = new Map();
  const messages: unknown[][] = [];
  const frame = { url: "http://localhost:5173/", send: (...args: unknown[]) => messages.push(args) };
  const contents = { mainFrame: frame, isDestroyed: () => false };
  const event = { senderFrame: frame, sender: contents };
  const generation = new AbortController();
  const requests: { url: string; init: RequestInit; stream: ReadableStreamDefaultController }[] = [];
  const invalidate = installSessionTrialIpc({
    ipc: { handle: (name, handler) => handlers.set(name, handler) },
    getWindow: () => ({ isDestroyed: () => false, webContents: contents }) as Electron.BrowserWindow,
    documentUrl: () => "http://localhost:5173/",
    packaged, qualified,
    runtime: {
      runReady: async (operation, options) => {
        assert.equal(options?.expectedWorkspaceIdentity, "workspace");
        await Promise.resolve();
        return operation({
          workspaceIdentity: "workspace", signal: generation.signal, port: 1234, token,
          isCurrent: () => !generation.signal.aborted,
        } as import("../electron/workspaceRuntime.ts").ReadyBackendContext);
      },
    },
    fetchImpl: async (url, init) => new Response(new ReadableStream({
      start(stream) { requests.push({ url, init: init!, stream }); },
    }), { headers: { "content-type": "application/x-ndjson" } }),
  });
  const start = (id = run, workspace = "workspace", from = event) =>
    handlers.get("session-trial:start")(from, workspace, id);
  const stop = (id = run) => handlers.get("session-trial:stop")(event, id);
  const write = (text: string) => requests.at(-1)!.stream.enqueue(new TextEncoder().encode(text));
  async function open(id = run) {
    const started = start(id);
    await tick();
    write(JSON.stringify(empty) + "\n");
    await started;
  }
  return { start, stop, open, write, requests, messages, generation, invalidate, event };
}

test("only a qualified development main document can start with a scoped desktop credential", async () => {
  for (const options of [{ packaged: true }, { qualified: false }, { token: "" }]) {
    const f = fixture(options);
    await assert.rejects(f.start());
    assert.equal(f.requests.length, 0);
  }
  const f = fixture();
  await assert.rejects(f.start(run, "workspace", { ...f.event, senderFrame: { ...f.event.senderFrame } }));
  await assert.rejects(f.start(run, "other"));
  await assert.rejects(f.start(run, ""));
  await assert.rejects(f.start("invalid" as typeof run));
  assert.equal(f.requests.length, 0);
});

test("start waits for empty counts, forwards split updates and aborts without retry on disconnect", async () => {
  const f = fixture();
  const started = f.start();
  await tick();
  const [{ url, init, stream }] = f.requests;
  assert.equal(url, "http://127.0.0.1:1234/orklore/session-trial");
  assert.equal(init.method, "POST");
  assert.equal(init.body, undefined);
  assert.equal(init.redirect, "error");
  assert.equal(new Headers(init.headers).get("x-orkworks-open-plan-token"), "desktop");
  f.write(JSON.stringify(empty));
  await tick();
  assert.deepEqual(f.messages, []);
  f.write("\n" + JSON.stringify(update) + "\n");
  await started;
  await tick();
  stream.close();
  await tick();
  assert.deepEqual(f.messages, [empty, update, null].map(counts => ["session-trial:counts", run, counts]));
  assert.equal(init.signal?.aborted, true);
  assert.equal(f.requests.length, 1);
});

test("stop fences pending admission, stale stop and previous stream callbacks", async () => {
  const f = fixture();
  const pending = f.start();
  await f.stop();
  await assert.rejects(pending);
  assert.equal(f.requests.length, 0);
  await f.open();
  const next = crypto.randomUUID();
  await assert.rejects(f.start(next));
  await f.stop();
  assert.equal(f.requests[0].init.signal?.aborted, true);
  await f.open(next);
  await f.stop();
  assert.equal(f.requests[1].init.signal?.aborted, false);
  f.invalidate();
  assert.equal(f.requests[1].init.signal?.aborted, true);
  assert.deepEqual(f.messages.at(-1), ["session-trial:counts", next, null]);
});

test("runtime invalidation ends the connection immediately", async () => {
  const f = fixture();
  await f.open();
  f.generation.abort();
  assert.equal(f.requests[0].init.signal?.aborted, true);
  assert.deepEqual(f.messages.at(-1), ["session-trial:counts", run, null]);
});

test("rejects non-empty first counts and refuses unbounded or unexpected fields", async () => {
  for (const line of [JSON.stringify(update), JSON.stringify({ ...empty, prompt: "private" }),
    JSON.stringify({ ...empty, passed: -1 }), "x".repeat(1025)]) {
    const f = fixture();
    const pending = f.start();
    await tick();
    f.write(line + "\n");
    await assert.rejects(pending);
    assert.equal(f.requests[0].init.signal?.aborted, true);
    assert.deepEqual(f.messages, [], "a rejected start must not race a disconnect message");
  }
});

test("a stalled heartbeat ends the run even if the transport stays open", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const f = fixture();
  await f.open();
  t.mock.timers.tick(10_000);
  f.write(JSON.stringify(empty) + "\n");
  await tick();
  t.mock.timers.tick(10_000);
  assert.equal(f.requests[0].init.signal?.aborted, false);
  t.mock.timers.tick(5_000);
  assert.equal(f.requests[0].init.signal?.aborted, true);
  assert.deepEqual(f.messages.at(-1), ["session-trial:counts", run, null]);
});

test("late counts from a stopped response cannot update or close the new run", async () => {
  const f = fixture();
  await f.open();
  await f.stop();
  const next = crypto.randomUUID();
  await f.open(next);
  f.requests[0].stream.enqueue(new TextEncoder().encode(JSON.stringify(update) + "\n"));
  await tick();
  assert.deepEqual(f.messages.at(-1), ["session-trial:counts", next, empty]);
  assert.equal(f.requests[1].init.signal?.aborted, false);
  await f.stop(next);
});
