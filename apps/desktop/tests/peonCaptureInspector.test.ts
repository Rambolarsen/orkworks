import assert from "node:assert/strict";
import { test } from "node:test";
import { createPeonCaptureInspector, visibleCaptureText, type CaptureBridge, type CaptureInspectorState, type CaptureView } from "../src/peonCaptureInspector.ts";

const target = { workspaceIdentity: "/fixture", sessionId: "s1", createdAt: "2026-12-11T09:00:00Z" };
const ready: CaptureView = { state: "ready", reason: null };
const marker = "{\"payload\":\"<script>synthetic inert marker</script>\"}";
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
const settle = async () => { await new Promise<void>(resolve => setImmediate(resolve)); };

function fixture(options: { qualified?: boolean } = {}) {
  const calls: Array<string | null> = [];
  let status = async () => ready;
  let arm = async (): Promise<CaptureView | null> => ({ state: "armed", reason: null });
  let preview = async () => marker;
  let save: CaptureBridge["save"] = async () => "saved";
  let invalidated: (() => void) | null = null;
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let nextTimer = 0;
  let current: CaptureInspectorState | undefined;
  const bridge: CaptureBridge = {
    select: async subject => {
      calls.push(subject?.sessionId ?? null);
      if (subject && options.qualified === false) throw new Error("not qualified");
    },
    arm: async () => { calls.push("arm"); return arm(); },
    status: async () => { calls.push("status"); return status(); },
    preview: async () => { calls.push("preview"); return preview(); },
    save: async () => { calls.push("save"); return save(); },
    discard: async () => { calls.push("discard"); },
    onInvalidated(callback) { invalidated = callback; return () => { invalidated = null; }; },
  };
  const owner = createPeonCaptureInspector(bridge, target, state => { current = state; }, {
    schedule(callback, delay) {
      const id = ++nextTimer;
      timers.set(id, { callback, delay });
      return () => { timers.delete(id); };
    },
  });
  return {
    owner, calls, timers, state: () => current!,
    setStatus: (next: typeof status) => { status = next; },
    setArm: (next: typeof arm) => { arm = next; },
    setPreview: (next: typeof preview) => { preview = next; },
    setSave: (next: typeof save) => { save = next; },
    invalidate: () => invalidated?.(),
    fire: async (delay: number) => {
      const next = [...timers].find(([, value]) => value.delay === delay);
      assert.ok(next, "expected timer");
      timers.delete(next[0]);
      next[1].callback();
      await settle();
    },
  };
}

test("unqualified inspector remains hidden and never arms or polls", async () => {
  const f = fixture({ qualified: false });
  await settle();
  assert.equal(f.state().available, false);
  f.owner.arm();
  await settle();
  assert.deepEqual(f.calls, ["s1"]);
  assert.equal(f.timers.size, 0);
  f.owner.dispose();
});

test("qualified inspector waits for explicit arm and preview; status is content-free", async () => {
  const f = fixture();
  await settle();
  assert.equal(f.state().available, true);
  assert.equal(f.state().phase, "idle");
  f.owner.arm();
  await settle();
  assert.equal(f.state().phase, "armed");
  assert.ok(!f.calls.includes("preview"));
  await f.fire(1000);
  assert.equal(f.state().phase, "ready");
  assert.equal(f.state().preview, null);
  f.owner.preview();
  await settle();
  assert.equal(f.state().preview, marker);
  f.owner.discard();
  assert.equal(f.state().preview, null);
  assert.equal(f.state().phase, "idle");
  assert.equal(f.timers.size, 0);
  assert.equal(f.calls.at(-1), "discard");
  f.owner.dispose();
});

test("native decline returns to idle; no status poll or preview", async () => {
  const f = fixture();
  await settle();
  f.setArm(async () => null);
  f.owner.arm();
  await settle();
  assert.equal(f.state().phase, "idle");
  assert.equal(f.timers.size, 0);
  assert.ok(!f.calls.includes("status"));
  f.owner.dispose();
});

test("ownership loss clears preview immediately; a late preview cannot restore it", async () => {
  const f = fixture();
  await settle();
  f.owner.arm();
  await settle();
  await f.fire(1000);
  const response = deferred<string>();
  f.setPreview(() => response.promise);
  f.owner.preview();
  await settle();
  assert.equal(f.state().previewPending, true);
  f.invalidate();
  assert.equal(f.state().preview, null);
  assert.equal(f.state().phase, "unavailable");
  response.resolve(marker);
  await settle();
  assert.equal(f.state().preview, null);
  assert.equal(f.timers.size, 0);
  f.owner.dispose();
});

test("status expiry or timeout clears an already displayed preview and stops polling", async () => {
  for (const expires of [true, false]) {
    const f = fixture();
    await settle();
    f.owner.arm();
    await settle();
    await f.fire(1000);
    f.owner.preview();
    await settle();
    assert.equal(f.state().preview, marker);
    const response = deferred<CaptureView>();
    f.setStatus(() => response.promise);
    await f.fire(1000);
    if (expires) {
      response.resolve({ state: "unavailable", reason: "expired" });
      await settle();
    } else {
      await f.fire(3000);
      response.resolve(ready);
      await settle();
    }
    assert.equal(f.state().preview, null);
    assert.equal(f.state().phase, "unavailable");
    assert.equal(f.timers.size, 0);
    f.owner.dispose();
  }
});

test("disposing an inspector cancels a pending confirmation and ignores late results", async () => {
  const f = fixture();
  await settle();
  const response = deferred<CaptureView | null>();
  f.setArm(() => response.promise);
  f.owner.arm();
  await settle();
  f.owner.dispose();
  assert.equal(f.calls.at(-1), null, "deselect immediately");
  response.resolve({ state: "armed", reason: null });
  await settle();
  assert.equal(f.timers.size, 0);
  assert.ok(!f.calls.includes("status"));
});

test("literal control characters are visible escapes; ordinary JSON and markup remain text", () => {
  assert.equal(visibleCaptureText(marker), marker);
  assert.equal(visibleCaptureText("text\u0001\u202e"), "text\\u0001\\u202e");
});

async function withPreview() {
  const f = fixture();
  await settle();
  f.owner.arm();
  await settle();
  await f.fire(1000);
  f.owner.save();
  assert.ok(!f.calls.includes("save"));
  f.owner.preview();
  await settle();
  return f;
}

test("export clears the in-memory preview and stops polling until the outcome", async () => {
  const f = await withPreview();
  const response = deferred<"unknown">();
  f.setSave(() => response.promise);
  f.owner.save();
  f.owner.save();
  assert.equal(f.state().phase, "exporting");
  assert.equal(f.state().preview, null);
  assert.equal(f.timers.size, 0);
  assert.equal(f.calls.filter(call => call === "save").length, 1);
  response.resolve("unknown");
  await settle();
  assert.equal(f.state().saveResult, "unknown");
  assert.equal(f.state().phase, "idle");
  f.owner.dispose();
});

test("native cancel keeps the unconsumed capture available for preview", async () => {
  const f = await withPreview();
  f.setSave(async () => "cancelled");
  f.owner.save();
  await settle();
  assert.equal(f.state().phase, "ready");
  assert.equal(f.state().preview, null);
  await f.fire(1000);
  f.owner.preview();
  await settle();
  assert.equal(f.state().preview, marker);
  f.owner.dispose();
});

test("a disposed inspector ignores a late save receipt", async () => {
  const f = await withPreview();
  const response = deferred<"saved">();
  f.setSave(() => response.promise);
  f.owner.save();
  f.owner.dispose();
  response.resolve("saved");
  await settle();
  assert.equal(f.state().saveResult, null);
});

test("discard during export still displays an uncertain commit result in the same inspector", async () => {
  const f = await withPreview();
  const response = deferred<"unknown">();
  f.setSave(() => response.promise);
  f.owner.save();
  f.owner.discard();
  assert.equal(f.calls.at(-1), "discard");
  assert.equal(f.state().phase, "exporting");
  f.invalidate();
  response.resolve("unknown");
  await settle();
  assert.equal(f.state().saveResult, "unknown");
  assert.equal(f.state().preview, null);
  f.owner.dispose();
});

test("a busy export leaves the new capture available without discarding it", async () => {
  const f = await withPreview();
  f.setSave(async () => "busy");
  f.owner.save();
  await settle();
  assert.equal(f.state().phase, "ready");
  assert.equal(f.state().saveResult, "busy");
  assert.ok(!f.calls.includes("discard"));
  await f.fire(1000);
  f.owner.preview();
  await settle();
  assert.equal(f.state().preview, marker);
  f.owner.dispose();
});
