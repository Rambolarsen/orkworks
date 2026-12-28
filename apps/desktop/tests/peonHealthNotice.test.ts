import assert from "node:assert/strict";
import test from "node:test";
import type { SessionInfo } from "../src/api.ts";
import { createPeonHealthMonitor } from "../src/peonHealthMonitor.ts";

const now = Date.parse("2026-12-19T12:00:00Z");
const iso = (ms: number) => new Date(ms).toISOString();
function attempt(time: number, state = "failed", id = "one") {
  return {
    id, lifecycle: "alive", sessionState: "active", memoryState: "live", created_at: iso(now - 900_000),
    peonDiagnostics: { schedulerState: state, lastAttemptAt: iso(time), lastSuccessfulInferenceAt: null,
      attemptCount: 99, reason: "PRIVATE", errorSummary: "PRIVATE" },
  } as SessionInfo;
}

test("Peon notices count distinct failures per session, stay bounded and expire", () => {
  const observe = createPeonHealthMonitor();
  const first = attempt(now);
  assert.equal(observe([first], now).message, null);
  assert.equal(observe([first, attempt(now, "failed", "two")], now + 1).message, null);
  assert.equal(observe([attempt(now, "idle")], now + 2).message, null);
  const second = attempt(now + 5000);
  const notice = observe([second], now + 5000);
  assert.match(notice.message!, /failed twice/i);
  assert.doesNotMatch(notice.message!, /PRIVATE/);
  assert.deepEqual(observe([second], now + 5000), notice);
  assert.equal(notice.nextCheckAt, now + 600_000);
  assert.equal(observe([second], now + 600_000).message, null);
});

test("success between polls, approval blocks, removed and historical sessions break a failure streak", () => {
  for (const reset of [
    [], [attempt(now, "completed")], [attempt(now, "blocked")],
    [{...attempt(now), lifecycle:"dead" as const}],
    [{...attempt(now), sessionState:"archived" as const}],
    [{...attempt(now), sessionState:"closed" as const}],
    [{...attempt(now), memoryState:"remembered" as const}],
  ]) {
    const observe = createPeonHealthMonitor();
    observe([attempt(now)], now);
    assert.equal(observe(reset, now + 1).message, null);
    assert.equal(observe([attempt(now + 2)], now + 2).message, null);
  }
  const observe = createPeonHealthMonitor();
  observe([attempt(now)], now);
  const next = attempt(now + 3);
  next.peonDiagnostics!.lastSuccessfulInferenceAt = iso(now + 1);
  assert.equal(observe([next], now + 3).message, null);
  assert.equal(observe([attempt(now + 4)], now + 4).message !== null, true);
  assert.equal(observe([attempt(now + 5,"completed")], now + 5).message, null);
});

test("only a real in-flight attempt can trigger a delay alert, even without another poll", () => {
  const observe = createPeonHealthMonitor();
  const busy = attempt(now,"in_flight");
  assert.equal(observe([busy], now).nextCheckAt, now + 120_000);
  assert.equal(observe([busy], now + 119_999).message, null);
  assert.match(observe([busy], now + 120_000).message!, /2 minutes/);
  assert.equal(observe([attempt(now,"idle")], now + 600_000).message, null);
  assert.equal(observe([attempt(now,"candidate")], now + 600_000).message, null);
});

test("missing Peon configuration never contributes to repeated inference failures", () => {
  const observe = createPeonHealthMonitor();
  for (const time of [now - 2000, now - 1000]) {
    const session = attempt(time);
    session.peonDiagnostics!.reason = "provider_not_applied";
    assert.equal(observe([session], time).message, null);
  }
  assert.equal(observe([attempt(now)], now).message, null);
  assert.match(observe([attempt(now + 1)], now + 1).message!, /failed twice/i);
});
