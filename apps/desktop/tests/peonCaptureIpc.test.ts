import assert from "node:assert/strict";
import { test } from "node:test";
import type { BrowserWindow, IpcMain, IpcMainInvokeEvent, MessageBoxOptions } from "electron";
import { installPeonCaptureIpc } from "../electron/peonCaptureIpc.ts";
import type { ReadyBackendContext, WorkspaceRuntime } from "../electron/workspaceRuntime.ts";

const url = "file:///fixture/dist/index.html";
const target = { workspaceIdentity: "/fixture", sessionId: "s1", createdAt: "2026-12-11T09:00:00Z" };
const captureId = "2d653034-d65c-4baf-aaf2-b6c41ea2321a";
const marker = "<script>inert synthetic capture</script>";
const live = { id: target.sessionId, created_at: target.createdAt, label: "Selected session", lifecycle: "alive", lifecyclePhase: "active", sessionState: "active" };
const receipt = (state: string) => ({ captureId, state, reason: null });
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}

function fixture() {
  const frame = { url };
  const webContents = { mainFrame: frame, isDestroyed: () => false };
  const window = { webContents, isDestroyed: () => false } as unknown as BrowserWindow;
  const invoke = { sender: webContents, senderFrame: frame } as unknown as IpcMainInvokeEvent;
  const handlers = new Map<string, (event: IpcMainInvokeEvent, ...args: unknown[]) => unknown>();
  const ipc = { handle: (name: string, handler: (event: IpcMainInvokeEvent, ...args: unknown[]) => unknown) => handlers.set(name, handler) } as Pick<IpcMain, "handle">;
  let qualified = true, debug = true, generation = 1;
  let session: unknown = live;
  let confirm = async (_options: MessageBoxOptions) => true;
  const dialogs: MessageBoxOptions[] = [];
  const invalidations: unknown[] = [];
  const calls: string[] = [];
  let reserve = async () => Response.json(receipt("reserved"));
  let arm = async () => Response.json(receipt("armed"));
  let renew = async () => new Response(null, { status: 204 });
  let revoke = async () => new Response(null, { status: 204 });
  let scheduled: (() => Promise<void>) | null = null;
  let pauseNextReady: (() => Promise<void>) | null = null;
  const renewalSequences: number[] = [];
  let preview = async () => Response.json({ payload: { preparedRows: [marker] } });
  let status = async () => Response.json(receipt("ready"));
  const context: ReadyBackendContext = {
    port: 4123, url: "http://127.0.0.1:4123", token: "synthetic-main-token", generation,
    workspaceIdentity: target.workspaceIdentity, workspacePath: target.workspaceIdentity, activeHarnessRevision: 0,
    signal: new AbortController().signal, isCurrent: () => generation === 1,
    assertCurrent() { assert.ok(this.isCurrent()); },
  };
  const runtime = {
    getReadyNavigationIdentity: () => ({ workspaceIdentity: target.workspaceIdentity, generation, isCurrent: () => generation === 1 }),
    runReady: async (op: (ctx: ReadyBackendContext) => Promise<unknown>) => {
      const pause = pauseNextReady;
      pauseNextReady = null;
      if (pause) await pause();
      return op(context);
    },
  } as Pick<WorkspaceRuntime, "getReadyNavigationIdentity" | "runReady">;
  const owner = installPeonCaptureIpc({
    ipc, runtime, getWindow: () => window, documentUrl: () => url, qualified: () => qualified, debugEnabled: () => debug,
    confirm: async (_window, options) => { dialogs.push(options); return confirm(options); },
    notifyInvalidated: (frame: unknown) => { invalidations.push(frame); },
    schedule: (callback: () => Promise<void>, delayMs: number) => {
      assert.equal(delayMs, 2000);
      assert.equal(scheduled, null, "one timer only");
      scheduled = callback;
      return () => { if (scheduled === callback) scheduled = null; };
    },
    send: async (port, resource, options) => {
      assert.equal(port, context.port);
      assert.equal(options?.token, context.token);
      if (resource === "sessions") { calls.push("sessions"); return Response.json([session]); }
      assert.equal(resource, "sessions/s1/peon-evaluation-capture");
      const body = options?.jsonBody as { action: string; captureId?: string; leaseSequence?: number };
      assert.deepEqual(body, body.action === "reserve" ? { action: "reserve" }
        : body.action === "renew" ? { action: "renew", captureId, leaseSequence: body.leaseSequence }
        : { action: body.action, captureId });
      calls.push(body.action);
      if (body.action === "reserve") return reserve();
      if (body.action === "arm") return arm();
      if (body.action === "renew") {
        assert.equal(typeof body.leaseSequence, "number");
        renewalSequences.push(body.leaseSequence!);
        return renew();
      }
      if (body.action === "status") return status();
      if (body.action === "preview") return preview();
      if (body.action === "revoke") return revoke();
      throw new Error("Unexpected action");
    },
  });
  const call = (action: string, ...args: unknown[]) => Promise.resolve(handlers.get("peon-capture:" + action)!(invoke, ...args));
  return { call, owner, frame, invoke, handlers, calls, dialogs, invalidations,
    select: () => call("select", target),
    disable: () => { qualified = false; },
    hideDebug: () => { debug = false; },
    changeGeneration: () => { generation++; },
    replaceFrame: () => {
      webContents.mainFrame = { url };
      Object.assign(invoke, { senderFrame: webContents.mainFrame });
    },
    setSession: (value: unknown) => { session = value; },
    setConfirm: (next: typeof confirm) => { confirm = next; },
    pauseNextReady: (pause: () => Promise<void>) => { pauseNextReady = pause; },
    setReserve: (next: typeof reserve) => { reserve = next; },
    setArm: (next: typeof arm) => { arm = next; },
    setRenew: (next: typeof renew) => { renew = next; },
    setRevoke: (next: typeof revoke) => { revoke = next; },
    hasRenewal: () => scheduled !== null,
    fireRenewal: async () => {
      const callback = scheduled;
      assert.ok(callback);
      scheduled = null;
      await callback();
    },
    renewalSequences,
    setPreview: (next: typeof preview) => { preview = next; },
    setStatus: (next: typeof status) => { status = next; },
  };
}

test("unqualified, hidden-debug, foreign frame and foreign document requests cannot arm", async () => {
  const f = fixture();
  f.disable();
  await assert.rejects(f.select(), /unavailable/i);
  const g = fixture();
  g.hideDebug();
  await assert.rejects(g.select(), /unavailable/i);
  const h = fixture();
  const foreign = { ...h.invoke, senderFrame: {} } as IpcMainInvokeEvent;
  await assert.rejects(async () => h.handlers.get("peon-capture:select")!(foreign, target), /unavailable/i);
  h.frame.url = "https://example.invalid/";
  await assert.rejects(h.select(), /unavailable/i);
  for (const item of [f, g, h]) { assert.deepEqual(item.calls, []); assert.deepEqual(item.dialogs, []); }
});

test("only selected live creation identity can be confirmed; decline never arms", async () => {
  const f = fixture();
  await assert.rejects(f.call("arm"), /unavailable/i);
  await f.select();
  f.setSession({ ...live, lifecyclePhase: "ended" });
  await assert.rejects(f.call("arm"), /unavailable/i);
  f.setSession({ ...live, created_at: "replacement" });
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.equal(f.dialogs.length, 0);
  f.setSession(live);
  f.setConfirm(async () => false);
  assert.equal(await f.call("arm"), null);
  assert.equal(f.dialogs.length, 1);
  assert.match(f.dialogs[0].detail ?? "", /Selected session/);
  assert.match(f.dialogs[0].detail ?? "", /sensitive/i);
  assert.match(f.dialogs[0].detail ?? "", /outside.*history deletion/i);
  assert.ok(!f.calls.includes("arm"));
});

test("native confirmation revalidates the selected session and owns the opaque capture ID", async () => {
  const f = fixture();
  await f.select();
  assert.deepEqual(await f.call("arm"), { state: "armed", reason: null });
  assert.deepEqual(f.calls, ["sessions", "sessions", "reserve", "arm"]);
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.deepEqual(await f.call("status"), { state: "ready", reason: null });
  assert.equal(await f.call("preview"), JSON.stringify({ payload: { preparedRows: [marker] } }));
  await assert.rejects(f.call("preview", captureId), /unavailable/i);
  await f.call("discard");
  assert.equal(f.calls.at(-1), "revoke");
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("selection invalidation during confirmation never arms a new slot", async () => {
  const f = fixture();
  await f.select();
  const start = deferred<void>(), answer = deferred<boolean>();
  f.setConfirm(async () => { start.resolve(); return answer.promise; });
  const pending = f.call("arm");
  await start.promise;
  await f.call("select", null);
  answer.resolve(true);
  await assert.rejects(pending, /unavailable/i);
  assert.ok(!f.calls.includes("arm"));
});

test("late arm acknowledgement after window loss is revoked, not published or replaced", async () => {
  const f = fixture();
  await f.select();
  const start = deferred<void>(), response = deferred<Response>();
  f.setArm(async () => { start.resolve(); return response.promise; });
  const pending = f.call("arm");
  await start.promise;
  f.owner.invalidate();
  await f.select();
  await assert.rejects(f.call("arm"), /unavailable/i);
  response.resolve(Response.json(receipt("armed")));
  await assert.rejects(pending, /unavailable/i);
  assert.equal(f.calls.at(-1), "revoke");
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("late preview bytes never leave main after a selection change", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  const start = deferred<void>(), response = deferred<Response>();
  f.setPreview(async () => { start.resolve(); return response.promise; });
  const pending = f.call("preview");
  await start.promise;
  await f.call("select", null);
  response.resolve(Response.json({ payload: { preparedRows: [marker] } }));
  await assert.rejects(pending, (error: Error) => /unavailable/i.test(error.message) && !error.message.includes(marker));
  assert.equal(f.calls.at(-1), "revoke");
});

test("replaced backend generation and invalidated document block late status or preview", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  f.changeGeneration();
  await assert.rejects(f.call("preview"), /unavailable/i);
  assert.ok(!f.calls.includes("preview"));
  const g = fixture();
  await g.select();
  await g.call("arm");
  const start = deferred<void>(), response = deferred<Response>();
  g.setStatus(async () => { start.resolve(); return response.promise; });
  const pending = g.call("status");
  await start.promise;
  g.frame.url = "https://example.invalid/";
  response.resolve(Response.json(receipt("ready")));
  await assert.rejects(pending, /unavailable/i);
});

test("oversized response is refused; transient status contention does not consume the slot", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  f.setStatus(async () => new Response(null, { status: 409 }));
  await assert.rejects(f.call("status"), /unavailable/i);
  f.setStatus(async () => Response.json(receipt("ready")));
  assert.deepEqual(await f.call("status"), { state: "ready", reason: null });
  f.setPreview(async () => Response.json({ payload: "x".repeat(65536) }));
  await assert.rejects(f.call("preview"), /unavailable/i);
  f.setPreview(async () => Response.json({ payload: { preparedRows: [marker] } }));
  assert.equal(await f.call("preview"), JSON.stringify({ payload: { preparedRows: [marker] } }));
});

test("discard cancels pending owner confirmation without deselecting the session", async () => {
  const f = fixture();
  await f.select();
  const start = deferred<void>(), answer = deferred<boolean>();
  f.setConfirm(async () => { start.resolve(); return answer.promise; });
  const pending = f.call("arm");
  await start.promise;
  await f.call("discard");
  answer.resolve(true);
  await assert.rejects(pending, /unavailable/i);
  assert.ok(!f.calls.includes("arm"));
  f.setConfirm(async () => true);
  assert.deepEqual(await f.call("arm"), { state: "armed", reason: null });
});

test("discard before arm acknowledgement revokes the exact late slot", async () => {
  const f = fixture();
  await f.select();
  const start = deferred<void>(), response = deferred<Response>();
  f.setArm(async () => { start.resolve(); return response.promise; });
  const pending = f.call("arm");
  await start.promise;
  await f.call("discard");
  response.resolve(Response.json(receipt("armed")));
  await assert.rejects(pending, /unavailable/i);
  assert.equal(f.calls.at(-1), "revoke");
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("session creation changes while confirmation is open prevent arming", async () => {
  const f = fixture();
  await f.select();
  f.setConfirm(async () => { f.setSession({ ...live, created_at: "replacement" }); return true; });
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.ok(!f.calls.includes("arm"));
});

test("a new same-document frame cannot inherit the old frame's confirmed slot", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  f.replaceFrame();
  await assert.rejects(f.call("preview"), /unavailable/i);
  assert.ok(!f.calls.includes("preview"));
  await f.select();
  assert.equal(f.calls.at(-1), "revoke");
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("invalid target and raw response errors cannot authorize capture or leak content", async () => {
  const f = fixture();
  await assert.rejects(f.call("select", { ...target, workspaceIdentity: "/other" }), /unavailable/i);
  await assert.rejects(f.call("select", { ...target, captureId }), /unavailable/i);
  assert.deepEqual(f.calls, []);
  await f.select();
  await f.call("arm");
  f.setPreview(async () => new Response(marker, { status: 503 }));
  await assert.rejects(f.call("preview"), (error: Error) => /unavailable/i.test(error.message) && !error.message.includes(marker));
});

test("capture requires affirmatively active organization state, including after confirmation", async () => {
  for (const sessionState of [null, undefined, "closed", "archived"]) {
    const f = fixture();
    await f.select();
    f.setSession({ ...live, sessionState });
    await assert.rejects(f.call("arm"), /unavailable/i);
    assert.equal(f.dialogs.length, 0);
    assert.ok(!f.calls.includes("arm"));
  }
  const f = fixture();
  await f.select();
  f.setConfirm(async () => { f.setSession({ ...live, sessionState: "closed" }); return true; });
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.ok(!f.calls.includes("arm"));
});

test("lost arm acknowledgement revokes the already known ID without renewal", async () => {
  const f = fixture();
  await f.select();
  f.setArm(async () => { throw new Error("synthetic ACK lost"); });
  f.setRevoke(async () => new Response(null, { status: 503 }));
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.deepEqual(f.calls, ["sessions", "sessions", "reserve", "arm", "revoke"]);
  assert.equal(f.hasRenewal(), false);
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("late reservation acknowledgement cannot arm an obsolete selection", async () => {
  const f = fixture();
  await f.select();
  const start = deferred<void>(), response = deferred<Response>();
  f.setReserve(async () => { start.resolve(); return response.promise; });
  const pending = f.call("arm");
  await start.promise;
  await f.call("select", null);
  response.resolve(Response.json(receipt("reserved")));
  await assert.rejects(pending, /unavailable/i);
  assert.equal(f.calls.at(-1), "revoke");
  assert.ok(!f.calls.includes("arm"));
  assert.equal(f.hasRenewal(), false);
});

test("renewal is serialized, sequenced and stopped on failed renewal or revoke", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  assert.equal(f.hasRenewal(), true);
  await f.fireRenewal();
  assert.deepEqual(f.renewalSequences, [1]);
  assert.equal(f.hasRenewal(), true);
  f.setRenew(async () => new Response(null, { status: 503 }));
  f.setRevoke(async () => { throw new Error("synthetic revoke lost"); });
  await f.fireRenewal();
  assert.deepEqual(f.renewalSequences, [1, 2]);
  assert.equal(f.hasRenewal(), false);
  assert.equal(f.calls.at(-1), "revoke");
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("one late in-flight renewal cannot restore ownership or schedule another", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  const start = deferred<void>(), response = deferred<Response>();
  f.setRenew(async () => { start.resolve(); return response.promise; });
  const pending = f.fireRenewal();
  await start.promise;
  assert.equal(f.hasRenewal(), false, "no concurrent timer");
  await f.call("discard");
  response.resolve(new Response(null, { status: 204 }));
  await pending;
  assert.equal(f.hasRenewal(), false);
  assert.deepEqual(f.renewalSequences, [1]);
  await assert.rejects(f.call("preview"), /unavailable/i);
});

test("cancel while renewal waits for backend readiness prevents the send", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  const start = deferred<void>(), resume = deferred<void>();
  f.pauseNextReady(async () => { start.resolve(); await resume.promise; });
  const pending = f.fireRenewal();
  await start.promise;
  await f.call("discard");
  resume.resolve();
  await pending;
  assert.deepEqual(f.renewalSequences, []);
  assert.equal(f.hasRenewal(), false);
});

test("lost reservation receipt never issues an arm or renewal", async () => {
  const f = fixture();
  await f.select();
  f.setReserve(async () => { throw new Error("synthetic reservation ACK lost"); });
  await assert.rejects(f.call("arm"), /unavailable/i);
  assert.deepEqual(f.calls, ["sessions", "sessions", "reserve"]);
  assert.equal(f.hasRenewal(), false);
});

test("lease loss notifies only the owning frame immediately before revoke settles", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  f.setRenew(async () => new Response(null, { status: 503 }));
  const started = deferred<void>(), response = deferred<Response>();
  f.setRevoke(async () => { started.resolve(); return response.promise; });
  const pending = f.fireRenewal();
  await started.promise;
  assert.deepEqual(f.invalidations, [f.frame]);
  assert.equal(f.hasRenewal(), false);
  await assert.rejects(f.call("preview"), /unavailable/i);
  response.resolve(new Response(null, { status: 204 }));
  await pending;
});

test("main lifecycle loss notifies selected frame even while confirmation is pending", async () => {
  const f = fixture();
  await f.select();
  const started = deferred<void>(), answer = deferred<boolean>();
  f.setConfirm(async () => { started.resolve(); return answer.promise; });
  const pending = f.call("arm");
  await started.promise;
  f.owner.invalidate();
  assert.deepEqual(f.invalidations, [f.frame]);
  answer.resolve(true);
  await assert.rejects(pending, /unavailable/i);
  assert.ok(!f.calls.includes("reserve"));
});

test("deselect while preview waits for backend readiness prevents raw request", async () => {
  const f = fixture();
  await f.select();
  await f.call("arm");
  const start = deferred<void>(), resume = deferred<void>();
  f.pauseNextReady(async () => { start.resolve(); await resume.promise; });
  const pending = f.call("preview");
  await start.promise;
  await f.call("select", null);
  resume.resolve();
  await assert.rejects(pending, /unavailable/i);
  assert.ok(!f.calls.includes("preview"), "obsolete renderer must not request packet bytes");
});
