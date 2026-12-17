import test from "node:test";
import assert from "node:assert/strict";
import { buildActionsOverview, canonicalAttentionSessionIds, selectNextAttentionSessionId } from "../src/actionsOverview.ts";
import type { SessionInfo, WorkflowRecommendation } from "../src/api.ts";
import { unverifiedRecommendation } from './fixtures/unverifiedAdvice.ts';

const session = (id: string, fields: Partial<SessionInfo>): SessionInfo => ({
  id, label: id, cwd: "/repo", created_at: "2026-10-14T10:00:00Z", status: "running", lifecycle: "alive", ...fields,
});
const recommendation = (id: string): WorkflowRecommendation => ({
  id, title: id, status: "proposed", summary: "Suggested improvement", type: "improve_workflow",
  workspaceId: "workspace", chainId: "chain", chainDepth: 0, priority: "medium",
  reason: [], evidence: [], sourceSessionIds: [], targetSessionId: null,
  suggestedHarnessId: null, suggestedModel: null, suggestedWorkingDirectory: null, suggestedPrompt: null,
  confidence: "high", requiresApproval: true, dedupeKey: `improve_workflow:v1:${id}`,
  createdAt: "2026-10-14T10:00:00Z", updatedAt: "2026-10-14T10:00:00Z", expiresAt: null,
  rollupMemberIds: [], rollupMemberDedupeKeys: [], rollupGeneration: null, rolledUpBy: null,
  completionPacket: null, audit: null, proposedChange: null,
  workflowImprovement: {
    proposedImprovement: "Add a review step", targetSurface: "instructions", observationIds: [],
    recurrenceCount: 1, affectedSessionIds: [], impact: "medium", expectedBenefit: "Fewer defects",
    supersedesRecommendationId: null, dismissalWatermark: null,
  },
});

test('unverified Actions rows retain warning origin and suppress unsupported prose', () => {
  const item = unverifiedRecommendation();
  const model = buildActionsOverview([], 'ready', [item], 'ready');
  assert.equal((model.rows[0] as any).unverifiedAdvice, true);
  delete item.verificationStatus;
  assert.deepEqual(buildActionsOverview([], 'ready', [item], 'ready').rows, []);
});

test("canonical attention order precedes recommendations; dead history cannot become live attention", () => {
  const model = buildActionsOverview([
    session("idle", { attention: "idle" }), session("working", { attention: "working" }),
    session("blocked", { attention: "blocked" }), session("needs", { attention: "needs_you" }),
    session("failed", { attention: "failed" }),
    session("old", { lifecycle: "dead", attention: "needs_you", terminalOutcome: "ended" }),
    session("capped", { attention: "capped" }),
  ], "ready", [recommendation("r2"), recommendation("r1")], "ready");
  assert.deepEqual(model.rows.map(row => row.key), [
    "session:needs", "session:blocked", "session:failed", "session:working", "session:idle",
    "recommendation:r2", "recommendation:r1",
  ]);
  assert.equal(model.sessionCount, 3);
  assert.equal(model.recommendationCount, 2);
  assert.equal(model.rows[0].group, "Needs You");
});

test("unavailable and partial sources preserve known rows and never claim zero", () => {
  const model = buildActionsOverview([session("blocked", { attention: "blocked" })], "unavailable", [], "partial");
  assert.equal(model.sessionCount, null);
  assert.equal(model.recommendationCount, null);
  assert.equal(model.rows[0].unavailable, true);
  assert.match(model.sessionCountLabel, /unavailable/i);
  assert.match(model.recommendationCountLabel, /partial/i);
});

test("session and recommendation identities are distinct and duplicate source entries count once", () => {
  const rec = recommendation("same");
  const model = buildActionsOverview([
    session("same", { attention: "needs_you" }), session("same", { attention: "needs_you" }),
  ], "ready", [rec, rec], "ready");
  assert.deepEqual(model.rows.map(row => row.key), ["session:same", "recommendation:same"]);
  assert.equal(model.sessionCount, 1);
  assert.equal(model.recommendationCount, 1);
});

test("archived stale lifecycle never becomes a current action obligation", () => {
  const model = buildActionsOverview([
    session("saved", {sessionState:"archived", lifecycle:"alive", attention:"needs_you"}),
    session("live", {sessionState:"active", attention:"working"}),
  ], "ready", [], "ready");
  assert.deepEqual(model.rows.map(row => row.id), ["live"]);
});

test("live Needs You sessions carry verified attentionReason and change revision when the wait reason changes", () => {
  const approval = buildActionsOverview([
    session("s1", { attention: "needs_you", attentionReason: "approval" }),
    session("s2", { attention: "needs_you", attentionReason: "question" }),
    session("s3", { attention: "needs_you" }),
  ], "ready", [], "ready");
  assert.equal(approval.sessionCount, 3);
  assert.deepEqual(approval.rows.map(row => [row.id, row.group, row.attentionReason ?? null]), [
    ["s1", "Needs You", "approval"],
    ["s2", "Needs You", "question"],
    ["s3", "Needs You", null],
  ]);

  const replaced = buildActionsOverview([
    session("s1", { attention: "needs_you", attentionReason: "question" }),
  ], "ready", [], "ready");
  assert.notEqual(replaced.rows[0].revision, approval.rows[0].revision);

  const generic = buildActionsOverview([
    session("s1", { attention: "needs_you" }),
  ], "ready", [], "ready");
  assert.equal(generic.rows[0].attentionReason, undefined);
  assert.notEqual(generic.rows[0].revision, replaced.rows[0].revision);
});

test("canonicalAttentionSessionIds and selectNextAttentionSessionId cycle live attention sessions in canonical order with wrap-around", () => {
  const sessions = [
    session("working-1", { attention: "working" }),
    session("failed-1", { attention: "failed" }),
    session("dead-needs", { lifecycle: "dead", status: "ended", attention: "needs_you" }),
    session("blocked-1", { attention: "blocked" }),
    session("needs-1", { attention: "needs_you" }),
    session("archived-blocked", { sessionState: "archived", lifecycle: "alive", attention: "blocked" }),
    session("needs-2", { attention: "waiting_for_input" }),
    session("idle-1", { attention: "idle" }),
  ];

  assert.deepEqual(canonicalAttentionSessionIds(sessions), ["needs-1", "needs-2", "blocked-1", "failed-1"]);

  // Starting from no selection or a non-attention session jumps to the first canonical attention session.
  assert.equal(selectNextAttentionSessionId(sessions, null), "needs-1");
  assert.equal(selectNextAttentionSessionId(sessions, "working-1"), "needs-1");

  // Cycles cleanly through canonical order and wraps around.
  assert.equal(selectNextAttentionSessionId(sessions, "needs-1"), "needs-2");
  assert.equal(selectNextAttentionSessionId(sessions, "needs-2"), "blocked-1");
  assert.equal(selectNextAttentionSessionId(sessions, "blocked-1"), "failed-1");
  assert.equal(selectNextAttentionSessionId(sessions, "failed-1"), "needs-1");

  // Single attention session stays selected; no attention sessions returns null.
  assert.equal(selectNextAttentionSessionId([session("only", { attention: "blocked" })], "only"), "only");
  assert.equal(selectNextAttentionSessionId([session("w", { attention: "working" }), session("i", { attention: "idle" })], "w"), null);
});
