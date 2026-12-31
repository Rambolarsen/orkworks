import test from "node:test";
import assert from "node:assert/strict";

import {
  countLiveSessionStatuses,
  mergeSessionsById,
  needsAttention,
  sessionAttentionStatus,
  sortSessions,
} from "../src/sessionSort.ts";
import type { SessionInfo } from "../src/api.ts";
import { buildActionsOverview } from "../src/actionsOverview.ts";

function session(
  id: string,
  lifecycle: NonNullable<SessionInfo["lifecycle"]>,
  attention?: SessionInfo["attention"],
): SessionInfo {
  return {
    id, label: id, status: "running", lifecycle, attention,
    cwd: "/tmp", created_at: "now", memoryState: lifecycle === "alive" ? "live" : "remembered",
    resumeStrategy: "none",
  };
}

test("needsAttention recognizes only actionable alive attention", () => {
  assert.equal(needsAttention("needs_you"), true);
  assert.equal(needsAttention("blocked"), true);
  assert.equal(needsAttention("failed"), true);
  assert.equal(needsAttention("working"), false);
  assert.equal(needsAttention("idle"), false);
  assert.equal(needsAttention("capped"), false);
});

test("dead sessions ignore attention and stay neutral without a terminal outcome", () => {
  assert.equal(sessionAttentionStatus(session("working", "alive", "working")), "working");
  assert.equal(sessionAttentionStatus(session("idle", "alive")), "idle");
  assert.equal(sessionAttentionStatus(session("dead", "dead", "blocked")), "neutral");
});

test("dead sessions surface their terminal outcome instead of erasing it", () => {
  assert.equal(sessionAttentionStatus({ ...session("dead-error", "dead"), terminalOutcome: "error" }), "error");
  assert.equal(sessionAttentionStatus({ ...session("dead-killed", "dead"), terminalOutcome: "killed" }), "killed");
  assert.equal(sessionAttentionStatus({ ...session("dead-ended", "dead"), terminalOutcome: "ended" }), "ended");
});

test("dead sessions without a recorded terminal outcome stay neutral", () => {
  assert.equal(sessionAttentionStatus(session("dead-legacy", "dead")), "neutral");
});

test("a session spawning or tearing down its PTY reads working", () => {
  assert.equal(sessionAttentionStatus(session("creating", "creating")), "working");
  assert.equal(sessionAttentionStatus(session("stopping", "stopping")), "working");
});

test("a session reads idle the instant it goes alive, even before the harness reports in", () => {
  assert.equal(sessionAttentionStatus(session("just-alive", "alive")), "idle");
});

test("sortSessions orders purely by lastActivityTimestamp descending, ignoring attention", () => {
  const olderButNeedsYou = {
    ...session("older-needs-you", "alive", "needs_you"),
    lastActivityAt: "2026-08-01T10:00:00.000Z",
  };
  const newerButIdle = {
    ...session("newer-idle", "alive", "idle"),
    lastActivityAt: "2026-08-01T11:00:00.000Z",
  };

  const ordered = sortSessions([olderButNeedsYou, newerButIdle]);

  assert.deepEqual(ordered.map((item) => item.id), ["newer-idle", "older-needs-you"]);
});

test("sortSessions orders by most recent activity when timestamps differ", () => {
  const stale = { ...session("4Seems the branch", "alive", "idle"), lastActivityAt: "2026-07-28T08:00:00.000Z" };
  const recent = { ...session("keep going", "alive", "idle"), lastActivityAt: "2026-07-28T21:00:00.000Z" };

  const ordered = sortSessions([stale, recent]);

  assert.deepEqual(ordered.map((item) => item.id), ["keep going", "4Seems the branch"]);
});

test("sortSessions keeps a live session in place after a terminal repaint", () => {
  const stale = { ...session("stale", "alive", "idle"), lastActivityAt: "2026-07-28T21:00:00.000Z" };
  const recentOutput = {
    ...session("recent-output", "alive", "idle"),
    lastActivityAt: "2026-07-28T08:00:00.000Z",
    lastOutputAt: "2026-07-28T22:00:00.000Z",
  };

  assert.deepEqual(sortSessions([stale, recentOutput]).map((item) => item.id), ["stale", "recent-output"]);
});

test("mergeSessionsById returns a [list, nextLastResortAt] tuple for an initial empty list, with nextLastResortAt === now", () => {
  const now = new Date("2026-08-15T12:00:00.000Z");
  const lastResortAt = new Date("2026-08-15T11:59:55.000Z");
  const incoming = [session("a", "alive"), session("b", "alive")];

  const [merged, nextLastResortAt] = mergeSessionsById([], incoming, lastResortAt, now);

  assert.equal(merged.length, 2);
  assert.equal(nextLastResortAt, now);
});

test("mergeSessionsById drops existing rows absent from an authoritative polling snapshot", () => {
  const existing = session("existing", "alive");
  const polledNew = session("new", "alive");
  const createdNew = { ...polledNew, label: "created-new" };

  const [merged] = mergeSessionsById([existing, polledNew], [createdNew]);

  assert.deepEqual(merged.map((item) => item.id), ["new"]);
  assert.strictEqual(merged.find((item) => item.id === "new"), createdNew);
});

test("mergeSessionsById drops every existing row when the polling snapshot is empty", () => {
  const [merged] = mergeSessionsById([session("forgotten", "dead")], []);
  assert.deepEqual(merged, []);
});

test("mergeSessionsById sorts an initial polling snapshot deterministically", () => {
  const incoming = [
    session("dead", "dead"),
    session("idle", "alive", "idle"),
    session("needs-you", "alive", "needs_you"),
  ];

  const [merged] = mergeSessionsById([], incoming);
  assert.deepEqual(merged, sortSessions(incoming));
});

test("mergeSessionsById throttle holds visual order for 29s under rapid data churn", () => {
  const start = new Date("2026-08-15T12:00:00.000Z");
  const a = { ...session("a", "alive", "working"), lastActivityAt: "2026-08-15T12:00:00.000Z" };
  const b = { ...session("b", "alive", "working"), lastActivityAt: "2026-08-15T11:00:00.000Z" };

  const [first, lastResortAt1] = mergeSessionsById([], [a, b], new Date(0), start);
  assert.deepEqual(first.map((item) => item.id), ["a", "b"]);

  // 29s later, b emits output that would otherwise move it to top
  const churnedB = { ...b, lastActivityAt: "2026-08-15T12:00:29.000Z" };
  const [second, lastResortAt2] = mergeSessionsById(
    first,
    [churnedB, a],
    lastResortAt1,
    new Date("2026-08-15T12:00:29.000Z"),
  );
  assert.deepEqual(second.map((item) => item.id), ["a", "b"]); // visual order preserved
  assert.equal(lastResortAt2, lastResortAt1); // throttle unchanged
  assert.equal(second.find((item) => item.id === "b")?.lastActivityAt, "2026-08-15T12:00:29.000Z");
});

test("mergeSessionsById throttle fires a full re-sort at 30s", () => {
  const start = new Date("2026-08-15T12:00:00.000Z");
  const a = { ...session("a", "alive", "working"), lastActivityAt: "2026-08-15T12:00:00.000Z" };
  const b = { ...session("b", "alive", "working"), lastActivityAt: "2026-08-15T11:00:00.000Z" };

  const [first, lastResortAt1] = mergeSessionsById([], [a, b], new Date(0), start);

  const churnedB = { ...b, lastActivityAt: "2026-08-15T12:00:30.000Z" };
  const at30s = new Date("2026-08-15T12:00:30.000Z");
  const [second, lastResortAt2] = mergeSessionsById(first, [churnedB, a], lastResortAt1, at30s);
  assert.deepEqual(second.map((item) => item.id), ["b", "a"]); // re-sort fires
  assert.equal(lastResortAt2, at30s);
});

test("mergeSessionsById bypasses throttle when a new session appears in the poll", () => {
  const start = new Date("2026-08-15T12:00:00.000Z");
  const a = { ...session("a", "alive", "working"), lastActivityAt: "2026-08-15T11:00:00.000Z" };

  const [first, lastResortAt1] = mergeSessionsById([], [a], new Date(0), start);

  const b = { ...session("b", "alive", "working"), lastActivityAt: "2026-08-15T12:00:05.000Z" };
  const at5s = new Date("2026-08-15T12:00:05.000Z"); // throttle not expired
  const [second] = mergeSessionsById(first, [a, b], lastResortAt1, at5s);
  assert.deepEqual(second.map((item) => item.id), ["b", "a"]); // ID-set change re-sorts
});

test("mergeSessionsById bypasses throttle when a session disappears from the poll", () => {
  const start = new Date("2026-08-15T12:00:00.000Z");
  const a = { ...session("a", "alive", "working"), lastActivityAt: "2026-08-15T11:00:00.000Z" };
  const b = { ...session("b", "alive", "working"), lastActivityAt: "2026-08-15T12:00:00.000Z" };

  const [first, lastResortAt1] = mergeSessionsById([], [a, b], new Date(0), start);

  const at5s = new Date("2026-08-15T12:00:05.000Z"); // throttle not expired
  const [second] = mergeSessionsById(first, [a], lastResortAt1, at5s);
  assert.deepEqual(second.map((item) => item.id), ["a"]); // dropped + re-sorted
});


test("live status counts use exclusive buckets and the same distinct attention IDs as Actions", () => {
  const rows = [
    session("working", "alive", "working"), session("creating", "creating", "failed"),
    session("stopping", "stopping", "blocked"), session("idle", "alive", "idle"),
    session("unreported-alive", "alive"), session("input", "alive", "needs_you"),
    session("legacy", "alive", "waiting_for_input" as SessionInfo["attention"]),
    session("blocked", "alive", "blocked"), session("failed", "alive", "failed"),
    session("capped", "alive", "capped"), { ...session("unknown", "alive"), lifecycle: undefined },
    { ...session("archived", "alive", "failed"), sessionState: "archived" as const },
    session("dead", "dead", "needs_you"),
    session("input", "alive", "working"), session("capped", "alive", "blocked"),
  ];
  const counts = countLiveSessionStatuses(rows);
  assert.deepEqual(counts, {
    working: 3, idle: 2, attention: 4, capped: 1, other: 1,
    needsInput: 2, blocked: 1, failed: 1,
  });
  assert.equal(counts.attention, buildActionsOverview(rows, "ready", [], "ready").sessionCount);
  assert.equal(counts.working + counts.idle + counts.attention + counts.capped + counts.other, 11);
  assert.deepEqual(countLiveSessionStatuses([]), {working: 0, idle: 0, attention: 0, capped: 0, other: 0, needsInput: 0, blocked: 0, failed: 0});
});

test("native uncertainty is neither idle nor an actionable alert", () => {
  const live = session("native", "alive", "unknown");
  assert.equal(sessionAttentionStatus(live), "unknown");
  assert.equal(needsAttention(sessionAttentionStatus(live)), false);
  const counts = countLiveSessionStatuses([live]);
  assert.equal(counts.idle, 0);
  assert.equal(counts.other, 1);
  const actions = buildActionsOverview([live], "ready", [], "ready");
  assert.equal(actions.sessionCount, 0);
  assert.equal(actions.rows[0]?.group, "Unknown");
});
