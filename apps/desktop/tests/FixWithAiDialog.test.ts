import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import type { SessionInfo, WorkflowRecommendation } from "../src/api.ts";
import type { HarnessConfig } from "../src/harnessTypes.ts";
import {
  buildRecommendationComposerSeed,
  canDraftRecommendationInNewSession,
  eligibleFixTargetSessions,
  isLiveCodingToolSession,
  resolveDefaultFixTargetSessionId,
} from "../src/taskmasterFixHandoff.ts";

function makeSession(overrides: Partial<SessionInfo> = {}): SessionInfo {
  return {
    id: "sess-1",
    label: "Codex work",
    harness: "Codex",
    harnessId: "codex",
    lifecycle: "alive",
    status: "running",
    cwd: "/tmp/repo",
    created_at: "2026-12-17T10:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
    ...overrides,
  };
}

function makeRecommendation(overrides: Partial<WorkflowRecommendation> = {}): WorkflowRecommendation {
  return {
    id: "rec-1",
    workspaceId: "/tmp/repo",
    chainId: "rec-1",
    chainDepth: 0,
    type: "improve_workflow",
    status: "proposed",
    priority: "medium",
    title: "Add deterministic verification",
    summary: "Keep repo checks consistent.",
    reason: ["Observed repeated test failures."],
    evidence: [],
    sourceSessionIds: ["sess-1"],
    targetSessionId: null,
    suggestedHarnessId: "codex",
    suggestedModel: "gpt-5.4",
    suggestedWorkingDirectory: null,
    suggestedPrompt: null,
    confidence: "high",
    requiresApproval: false,
    dedupeKey: "improve_workflow:v1:test:verify",
    createdAt: "2026-12-17T10:00:00Z",
    updatedAt: "2026-12-17T10:00:00Z",
    expiresAt: null,
    workflowImprovement: {
      proposedImprovement: "Add verify script",
      targetSurface: "test",
      observationIds: [],
      recurrenceCount: 2,
      affectedSessionIds: ["sess-1"],
      impact: "medium",
      expectedBenefit: "Faster verification.",
      supersedesRecommendationId: null,
      dismissalWatermark: null,
    },
    completionPacket: null,
    audit: null,
    rollupMemberIds: [],
    rollupMemberDedupeKeys: [],
    rollupGeneration: null,
    rolledUpBy: null,
    proposedChange: null,
    ...overrides,
  };
}

const HARNESSES: HarnessConfig[] = [
  { id: "codex", name: "Codex", retired: false, launch: { kind: "command-template", command: "codex", args: [], modelPrefix: null }, defaultModel: null, integration: null },
  { id: "claude-code", name: "Claude Code", retired: false, launch: { kind: "command-template", command: "claude", args: [], modelPrefix: null }, defaultModel: null, integration: null },
  { id: "generic-shell", name: "Shell", retired: false, launch: { kind: "platform-shell", login: true }, defaultModel: null, integration: null },
];

test("FixWithAiDialog is a confirm-modal with target live-session picker prefilled from the caller's draft", () => {
  const source = readFileSync(new URL("../src/components/FixWithAiDialog.tsx", import.meta.url), "utf8");

  assert.match(source, /role="dialog"/);
  assert.match(source, /aria-modal="true"/);
  assert.match(source, /initialPrompt/);
  assert.match(source, /targetSessions/);
  assert.match(source, /id="fix-with-ai-target-session"/);
  assert.match(source, /<select/);
  assert.match(source, /<textarea/);
  assert.match(source, /onConfirm\(prompt,\s*selectedSessionId\)/);
  assert.match(source, />Cancel</);
  assert.match(source, /Send to session/);
  assert.match(source, /e\.key === "Escape"/);
});

test("FixWithAiDialog traps Tab focus across select, textarea, and buttons and focuses on mount", () => {
  const source = readFileSync(new URL("../src/components/FixWithAiDialog.tsx", import.meta.url), "utf8");

  assert.match(source, /\.focus\(\)/);
  assert.match(source, /e\.key === "Tab"/);
  assert.match(source, /querySelectorAll/);
  assert.match(source, /select:not\(\[disabled\]\)/);
});

test("eligibleFixTargetSessions keeps only live coding-tool sessions (excluding stopped and generic-shell)", () => {
  const liveCodex = makeSession({ id: "live-codex", harnessId: "codex", lifecycle: "alive" });
  const liveClaude = makeSession({ id: "live-claude", harnessId: "claude-code", lifecycle: "alive" });
  const liveShell = makeSession({ id: "live-shell", harnessId: "generic-shell", harness: "generic-shell", lifecycle: "alive" });
  const stoppedCodex = makeSession({ id: "dead-codex", harnessId: "codex", lifecycle: "dead", status: "ended" });
  const archivedCodex = makeSession({ id: "arch-codex", harnessId: "codex", lifecycle: "dead", sessionState: "archived" });
  const missingTool = makeSession({ id: "unknown-tool", harnessId: undefined, harness: undefined, lifecycle: "alive" });

  assert.equal(isLiveCodingToolSession(liveCodex), true);
  assert.equal(isLiveCodingToolSession(liveShell), false);
  assert.equal(isLiveCodingToolSession(stoppedCodex), false);
  assert.equal(isLiveCodingToolSession(missingTool), false);

  const eligible = eligibleFixTargetSessions([liveShell, stoppedCodex, liveCodex, archivedCodex, liveClaude, missingTool]);
  assert.deepEqual(eligible.map((s) => s.id), ["live-codex", "live-claude"]);
});

test("resolveDefaultFixTargetSessionId defaults only when the selected session is an eligible live coding-tool session", () => {
  const candidates = [
    makeSession({ id: "live-codex" }),
    makeSession({ id: "live-claude", harnessId: "claude-code" }),
  ];

  assert.equal(resolveDefaultFixTargetSessionId(candidates, "live-claude"), "live-claude");
  assert.equal(resolveDefaultFixTargetSessionId(candidates, null), null);
  assert.equal(resolveDefaultFixTargetSessionId(candidates, "stopped-or-shell"), null);
  assert.equal(resolveDefaultFixTargetSessionId([], "live-codex"), null);
});

test("canDraftRecommendationInNewSession matches sidecar complete_indirect eligibility (ordinary unbound proposals only)", () => {
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation()), true);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ status: "accepted" })), false);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ type: "cleanup" })), false);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ requiresApproval: true })), false);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ targetSessionId: "sess-bound" })), false);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ targetSessionId: "" })), false);
  assert.equal(canDraftRecommendationInNewSession(makeRecommendation({ assessment: { accessRedacted: true } })), false);
  assert.equal(
    canDraftRecommendationInNewSession(makeRecommendation({
      assessment: { improvementReference: { version: 2, intent: "implementation" } },
    })),
    false,
  );
  assert.equal(
    canDraftRecommendationInNewSession(makeRecommendation({
      completionPacket: {
        schemaVersion: 1,
        evidenceVersion: 1,
        packetId: "pkt-1",
        sourceSessionId: "sess-1",
        observedAt: "2026-12-17T10:00:00Z",
        provenance: { sourceSessionId: "sess-1", workspaceId: "/tmp/repo", workspaceSnapshotId: "snap", observedAt: "2026-12-17T10:00:00Z" },
        subject: { workspaceId: "/tmp/repo", scope: "test", snapshotId: "snap", attribution: "unambiguous", changedPaths: ["a.ts"] },
        verification: null,
        review: null,
        missingEvidence: [],
        conflictingEvidence: [],
        action: { prompt: "Fix it", model: null, scope: "test", role: "fix" },
        readiness: "findings_need_fix",
        revision: 1,
        evidenceFingerprint: "a".repeat(64),
        approval: null,
        supersedesPacketId: null,
        lineage: [],
        completionIdempotencyKey: null,
      },
    })),
    false,
  );
  assert.equal(
    canDraftRecommendationInNewSession(makeRecommendation({
      assessment: { improvementReference: { version: 99, intent: "implementation" } as never },
    })),
    false,
  );
});

test("buildRecommendationComposerSeed prefills prompt and applies suggested tool/model only when available and enabled", () => {
  const seed = buildRecommendationComposerSeed(makeRecommendation(), HARNESSES, "draft-1");
  assert.equal(seed.key, "draft-1");
  assert.equal(seed.recommendationId, "rec-1");
  assert.equal(seed.harnessId, "codex");
  assert.equal(seed.model, "gpt-5.4");
  assert.match(seed.prompt, /GET \/taskmaster\/recommendations\/rec-1/);
  assert.match(seed.prompt, /POSTing to \/taskmaster\/recommendations\/rec-1\/complete/);
  assert.match(seed.prompt, /\{"indirect":true,"summary":"\.\.\."\}/);
  assert.doesNotMatch(seed.prompt, /optional JSON summary/);

  const rollupSeed = buildRecommendationComposerSeed(
    makeRecommendation({ id: "rollup-1", rollupMemberIds: ["m-1", "m-2"] }),
    HARNESSES,
    "draft-rollup",
  );
  assert.match(rollupSeed.prompt, /\{"indirect":true,"summary":"\.\.\."\}/);
  assert.doesNotMatch(rollupSeed.prompt, /optional JSON summary/);

  // Unavailable or generic-shell suggested harness is ignored so composer falls back to defaults.
  const unavailableSeed = buildRecommendationComposerSeed(
    makeRecommendation({ suggestedHarnessId: "aider", suggestedModel: "some-model" }),
    HARNESSES,
    "draft-2",
  );
  assert.equal(unavailableSeed.harnessId, undefined);
  assert.equal(unavailableSeed.model, undefined);

  const shellSeed = buildRecommendationComposerSeed(
    makeRecommendation({ suggestedHarnessId: "generic-shell", suggestedModel: "ignored" }),
    HARNESSES,
    "draft-3",
  );
  assert.equal(shellSeed.harnessId, undefined);
  assert.equal(shellSeed.model, undefined);
});
