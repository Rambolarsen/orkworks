import assert from "node:assert/strict";
import { test } from "node:test";
import { installCodexDiagnostics } from "../electron/codexDiagnostics.ts";

const target = { sessionId: "s1", createdAt: "now", workspaceIdentity: "ws" };
const generation = "2d653034-d65c-4baf-aaf2-b6c41ea2321a";
function fixture(approve = true) {
  const calls: string[] = [];
  const frame = { url: "file:///test" };
  const sender = { mainFrame: frame, isDestroyed: () => false };
  const event = { senderFrame: frame, sender };
  let current = true;
  let invoke!: (event: unknown, action: string, target: unknown) => Promise<unknown>;
  let view: unknown = { state: "recording", count: 0 };
  const invalidate = installCodexDiagnostics({
    ipc: { handle: (_name: string, fn: typeof invoke) => { invoke = fn; } },
    getWindow: () => ({ webContents: sender, isDestroyed: () => false }),
    documentUrl: () => frame.url, debugEnabled: () => true,
    runtime: {
      getReadyNavigationIdentity: () => ({ workspaceIdentity: "ws", generation: 1, isCurrent: () => current }),
      runReady: (fn: (ctx: unknown) => unknown) => fn({ workspaceIdentity: "ws", generation: 1, port: 123, token: "desktop" })
    },
    confirm: async () => approve,
    send: async (_port: number, path: string, opts: { token: string, jsonBody: { action: string } }) => {
      assert.equal(path, "sessions/s1/codex-diagnostic-control");
      assert.equal(opts.token, "desktop");
      calls.push(opts.jsonBody.action);
      return Response.json(opts.jsonBody.action === "check" ? { generation, format: 1 } : view);
    }
  } as unknown as Parameters<typeof installCodexDiagnostics>[0]);
  return { calls, invoke: (a: string, e: unknown = event) => invoke(e, a, target), invalidate, leave: () => { current = false }, view: (v: unknown) => { view = v } };
}

test("native consent precedes capture, only the original frame can operate it", async () => {
  const denied = fixture(false);
  assert.equal(await denied.invoke("start"), null);
  assert.deepEqual(denied.calls, ["check"]);
  const f = fixture();
  assert.equal(await f.invoke("start", {}), null);
  assert.deepEqual(await f.invoke("start"), { state: "recording", count: 0 });
  assert.deepEqual(f.calls, ["check", "start"]);
  assert.equal(await f.invoke("status", {}), null);
  f.leave();
  assert.equal(await f.invoke("finish"), null);
  assert.deepEqual(f.calls, ["check", "start"]);
});
test("only bounded preview fields pass and dismissal ends the lease", async () => {
  const f = fixture();
  await f.invoke("start");
  f.view({ state: "preview", rows: [{ kind: "private", position: 1 }] });
  assert.equal(await f.invoke("finish"), null);
  assert.equal(await f.invoke("status"), null);
  const g = fixture();
  await g.invoke("start");
  await g.invoke("dismiss");
  assert.equal(await g.invoke("status"), null);
  assert.deepEqual(g.calls, ["check", "start", "dismiss"]);
});

test("only known fields and ordinals are shown, and invalidation stops reads", async () => {
  const f = fixture();
  await f.invoke("start");
  const row = {
    position: 1, kind: "PermissionRequest", delivery: "Posted", turn: 1, tool_use: null,
    fields: { model: true, permission_mode: false, tool_name: false, tool_response: false, hook_event_name: true },
    ignored: "private text",
  };
  f.view({ state: "preview", remainingMs: 500, rows: [row] });
  const preview = await f.invoke("finish");
  assert.deepEqual(preview, {
    state: "preview", remainingMs: 500,
    rows: ["PermissionRequest · Posted · turn #1 · tool use absent · hook_event_name, model"],
  });
  f.invalidate();
  assert.equal(await f.invoke("status"), null);
  assert.deepEqual(f.calls, ["check", "start", "finish", "dismiss"]);
});
