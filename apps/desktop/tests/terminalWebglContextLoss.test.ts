import test from "node:test";
import assert from "node:assert/strict";

import { attachWebglAddon, createWarmSwitchTracker, deferWebglPromotion } from "../src/terminalWebgl.ts";

test("attachWebglAddon disposes the addon when WebGL context is lost", () => {
  let contextLossHandler: (() => void) | undefined;
  let loaded = false;
  let disposed = 0;

  const addon = {
    onContextLoss(handler: () => void) {
      contextLossHandler = handler;
      return { dispose() {} };
    },
    dispose() {
      disposed += 1;
    },
  };

  const release = attachWebglAddon(
    {
      loadAddon(candidate) {
        assert.equal(candidate, addon);
        loaded = true;
      },
    },
    () => addon,
  );

  assert.equal(loaded, true);
  assert.equal(disposed, 0);
  assert.ok(contextLossHandler, "expected onContextLoss handler to be registered");

  contextLossHandler();
  release();
  assert.equal(disposed, 1);
});

test("attachWebglAddon tolerates addon construction or load failures", () => {
  assert.doesNotThrow(() => {
    attachWebglAddon(
      {
        loadAddon() {
          throw new Error("webgl unavailable");
        },
      },
      () => ({
        onContextLoss() {
          return { dispose() {} };
        },
        dispose() {},
      }),
    );
  });
});

test("release disposes the addon then loses only its new WebGL context once", () => {
  const events: string[] = [];
  let loaded = false;
  let contextLossHandler: (() => void) | undefined;
  const existing = { getContext() { events.push("old canvas probed"); return null; } };
  const overlay = { getContext() { return null; } };
  const renderer = {
    getContext(type: string) {
      assert.equal(type, "webgl2");
      return {
        getExtension(name: string) {
          assert.equal(name, "WEBGL_lose_context");
          return { loseContext() { events.push("lose"); } };
        },
      };
    },
  };
  const element = {
    querySelectorAll() { return loaded ? [existing, overlay, renderer] : [existing]; },
  } as unknown as HTMLElement;
  const release = attachWebglAddon({
    element,
    loadAddon() { loaded = true; },
  }, () => ({
    onContextLoss(handler: () => void) { contextLossHandler = handler; },
    dispose() { events.push("dispose"); },
  }));

  release();
  release();
  contextLossHandler?.();
  assert.deepEqual(events, ["dispose", "lose"]);
});

test("an involuntary context loss retains the existing fallback without a second loss", () => {
  let handler: (() => void) | undefined;
  let loaded = false;
  let disposed = 0;
  let losses = 0;
  const element = {
    querySelectorAll() {
      return loaded ? [{ getContext: () => ({ getExtension: () => ({ loseContext: () => losses++ }) }) }] : [];
    },
  } as unknown as HTMLElement;
  const release = attachWebglAddon({ element, loadAddon() { loaded = true; } }, () => ({
    onContextLoss(next: () => void) { handler = next; },
    dispose() { disposed++; },
  }));

  assert.ok(handler);
  handler();
  release();
  assert.equal(disposed, 1);
  assert.equal(losses, 0);
});

test("pending WebGL promotion is invisible to inactive terminals and cancels before attachment", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  let attachments = 0;
  let releases = 0;
  const release = deferWebglPromotion(() => {
    attachments++;
    return () => { releases++; };
  });
  assert.equal(attachments, 0);
  mock.timers.tick(79);
  assert.equal(attachments, 0);
  release();
  release();
  mock.timers.tick(100);
  assert.equal(attachments, 0);
  assert.equal(releases, 0);
});

test("settled WebGL promotion attaches once and releases immediately", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  let attachments = 0;
  let releases = 0;
  const release = deferWebglPromotion(() => {
    attachments++;
    return () => { releases++; };
  });
  mock.timers.tick(79);
  assert.equal(attachments, 0);
  mock.timers.tick(1);
  assert.equal(attachments, 1);
  mock.timers.tick(100);
  assert.equal(attachments, 1);
  release();
  assert.equal(releases, 1);
  release();
  assert.equal(releases, 1);
});

test("warm session browsing avoids WebGL churn across slower repeated arrow taps", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  let attachments = 0;
  let releases = 0;
  const attach = () => {
    attachments++;
    return () => { releases++; };
  };
  const first = deferWebglPromotion(attach, 250);
  mock.timers.tick(125);
  assert.equal(attachments, 0, "an intermediate browse selection does not promote");
  first();
  const final = deferWebglPromotion(attach, 250);
  mock.timers.tick(249);
  assert.equal(attachments, 0);
  mock.timers.tick(1);
  assert.equal(attachments, 1, "the settled selection promotes exactly once");
  final();
  assert.equal(releases, 1);
});

test("only consecutive distinct warm terminals inside the browse delay form a burst", () => {
  const record = createWarmSwitchTracker();
  assert.equal(record("a", 0), false);
  assert.equal(record("b", 249), true);
  assert.equal(record("a", 499), false, "the full delay has elapsed");
  assert.equal(record("a", 500), false, "reattaching the same terminal is not a switch");
  assert.equal(record(null, 501), false, "a cold attachment breaks the burst");
  assert.equal(record("b", 502), false);
});
