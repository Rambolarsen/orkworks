import test from "node:test";
import assert from "node:assert/strict";

import {
  cancelBrainAnalysis,
  focusBrainAnalysis,
  getBrainAnalysis,
  parseBrainAnalysisAdmission,
  parseBrainAnalysisCancelResult,
  parseBrainAnalysisStatus,
  runBrainAnalysis,
  type BrainAnalysisConceptRating,
  type BrainAnalysisSnapshot,
  type BrainAnalysisStatus,
} from "../src/brainAnalysisApi.ts";

function sampleConcept(
  conceptId: string,
  maturity: number | null = 3,
): BrainAnalysisConceptRating {
  return {
    conceptId,
    maturity,
    rationale: `Observed ${conceptId} evidence.`,
    nextStep: maturity === 4 ? null : `Strengthen ${conceptId}.`,
    evidencePaths: ["AGENTS.md"],
  };
}

function sampleSnapshot(overrides: Partial<BrainAnalysisSnapshot> = {}): BrainAnalysisSnapshot {
  return {
    id: "snap-1",
    startedAt: "2026-12-06T08:00:00Z",
    completedAt: "2026-12-06T08:01:00Z",
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    gitHead: "abc123def456",
    bundleVersion: "brain-5",
    summary: "Strong agent docs with room to improve automated verification.",
    concepts: [
      sampleConcept("context-discovery", 3),
      sampleConcept("verification", null),
    ],
    coverage: 12,
    overallScore: 74,
    recommendationIds: ["rec-1", "rec-2"],
    ...overrides,
  };
}

function sampleStatus(overrides: Partial<BrainAnalysisStatus> = {}): BrainAnalysisStatus {
  const latest = sampleSnapshot();
  return {
    workspacePath: "/repo",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    bundleVersion: "brain-5",
    run: {
      id: "brain-run-1",
      state: "succeeded",
      isManual: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      startedAt: "2026-12-06T08:00:00Z",
      completedAt: "2026-12-06T08:01:00Z",
      error: null,
      snapshotId: "snap-1",
    },
    latestSnapshot: latest,
    previousSnapshot: null,
    snapshots: [latest],
    ...overrides,
  };
}

function withWindowOrkworks(
  orkworks: Partial<Window["orkworks"]>,
  fn: () => Promise<void>,
): Promise<void> {
  const previous = (globalThis as { window?: unknown }).window;
  (globalThis as { window?: unknown }).window = { orkworks };
  return fn().finally(() => {
    if (previous === undefined) {
      delete (globalThis as { window?: unknown }).window;
    } else {
      (globalThis as { window?: unknown }).window = previous;
    }
  });
}

test("parseBrainAnalysisStatus parses valid status including partial-coverage numeric score and omitted optionals", () => {
  const parsed = parseBrainAnalysisStatus({
    workspacePath: "/repo",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    backgroundEnabled: true,
    bundleVersion: "brain-5",
    run: {
      id: "brain-run-2",
      state: "running",
      isManual: false,
      provider: "codex",
      model: "gpt-5.4",
      startedAt: "2026-12-06T09:00:00Z",
    },
    latestSnapshot: {
      id: "snap-2",
      startedAt: "2026-12-06T08:00:00Z",
      completedAt: "2026-12-06T08:01:00Z",
      provider: "codex",
      model: "gpt-5.4",
      bundleVersion: "brain-5",
      summary: "Partial coverage still yields an honest numeric score.",
      concepts: [
        {
          conceptId: "verification",
          maturity: 2,
          rationale: "Basic tests exist.",
          evidencePaths: [],
        },
        {
          conceptId: "observability",
          maturity: null,
          rationale: "No telemetry configured yet.",
          evidencePaths: [],
        },
      ],
      coverage: 12,
      overallScore: 68,
      recommendationIds: [],
    },
    snapshots: [],
  }, "/repo");

  assert.equal(parsed.workspacePath, "/repo");
  assert.equal(parsed.configured, true);
  assert.equal(parsed.backgroundEnabled, true);
  assert.equal(parsed.reasoningEffort, null);
  assert.equal(parsed.unavailableReason, null);
  assert.equal(parsed.run?.state, "running");
  assert.equal(parsed.run?.completedAt, null);
  assert.equal(parsed.latestSnapshot?.coverage, 12);
  assert.equal(parsed.latestSnapshot?.overallScore, 68);
  assert.equal(parsed.latestSnapshot?.concepts[0].nextStep, null);
  assert.equal(parsed.latestSnapshot?.concepts[1].maturity, null);
});

test("parseBrainAnalysisStatus rejects malformed payloads and workspace mismatches", () => {
  assert.throws(() => parseBrainAnalysisStatus(null), /Invalid Brain analysis status/);
  assert.throws(() => parseBrainAnalysisStatus(sampleStatus(), "/other"), /Workspace changed/);
  assert.throws(
    () => parseBrainAnalysisStatus(sampleStatus({ workspacePath: null }), "/repo"),
    /Workspace changed/,
  );
  assert.throws(
    () => parseBrainAnalysisStatus({ ...sampleStatus(), run: { ...sampleStatus().run!, state: "bogus" } }),
    /Invalid Brain analysis run/,
  );
  assert.throws(
    () => parseBrainAnalysisStatus({
      ...sampleStatus(),
      latestSnapshot: sampleSnapshot({ coverage: 15 }),
    }),
    /Invalid Brain analysis snapshot/,
  );
  assert.throws(
    () => parseBrainAnalysisStatus({
      ...sampleStatus(),
      latestSnapshot: sampleSnapshot({ overallScore: 101 }),
    }),
    /Invalid Brain analysis snapshot/,
  );
  assert.throws(
    () => parseBrainAnalysisStatus({
      ...sampleStatus(),
      latestSnapshot: sampleSnapshot({
        concepts: [sampleConcept("verification", 5)],
      }),
    }),
    /Invalid Brain analysis concept/,
  );
});

test("parseBrainAnalysisAdmission and parseBrainAnalysisCancelResult validate exact contracts", () => {
  assert.deepEqual(
    parseBrainAnalysisAdmission({ outcome: "started", runId: "brain-run-1" }),
    { outcome: "started", runId: "brain-run-1", reason: null },
  );
  assert.deepEqual(
    parseBrainAnalysisAdmission({ outcome: "already_running", runId: "brain-run-1", reason: "Busy" }),
    { outcome: "already_running", runId: "brain-run-1", reason: "Busy" },
  );
  assert.deepEqual(
    parseBrainAnalysisAdmission({ outcome: "unavailable", reason: "Select Codex or Claude Code" }),
    { outcome: "unavailable", runId: null, reason: "Select Codex or Claude Code" },
  );
  assert.throws(() => parseBrainAnalysisAdmission({ outcome: "scheduled" }), /Invalid Brain analysis admission/);

  assert.deepEqual(
    parseBrainAnalysisCancelResult({ cancelled: true, runId: "brain-run-1" }),
    { cancelled: true, runId: "brain-run-1" },
  );
  assert.deepEqual(
    parseBrainAnalysisCancelResult({ cancelled: false }),
    { cancelled: false, runId: null },
  );
  assert.throws(() => parseBrainAnalysisCancelResult({ cancelled: "yes" }), /Invalid Brain analysis cancel/);
});

test("getBrainAnalysis, runBrainAnalysis, and cancelBrainAnalysis call preload bridge and enforce workspace matching", async () => {
  const seen: string[] = [];
  await withWindowOrkworks(
    {
      getBrainAnalysis: async (workspacePath) => {
        seen.push(`get:${workspacePath}`);
        return sampleStatus({ workspacePath }) as unknown as Record<string, unknown>;
      },
      runBrainAnalysis: async (workspacePath) => {
        seen.push(`run:${workspacePath}`);
        return { outcome: "started", runId: "brain-run-9" };
      },
      cancelBrainAnalysis: async (workspacePath) => {
        seen.push(`cancel:${workspacePath}`);
        return { cancelled: true, runId: "brain-run-9" };
      },
    },
    async () => {
      const status = await getBrainAnalysis("/repo");
      assert.equal(status.workspacePath, "/repo");
      const admission = await runBrainAnalysis("/repo");
      assert.equal(admission.outcome, "started");
      assert.equal(admission.runId, "brain-run-9");
      const cancelled = await cancelBrainAnalysis("/repo");
      assert.equal(cancelled.cancelled, true);
      assert.equal(cancelled.runId, "brain-run-9");
    },
  );
  assert.deepEqual(seen, ["get:/repo", "run:/repo", "cancel:/repo"]);

  await withWindowOrkworks(
    {
      getBrainAnalysis: async () => sampleStatus({ workspacePath: "/different" }) as unknown as Record<string, unknown>,
    },
    async () => {
      await assert.rejects(getBrainAnalysis("/repo"), /Workspace changed/);
    },
  );

  await withWindowOrkworks({}, async () => {
    await assert.rejects(getBrainAnalysis("/repo"), /Brain analysis IPC is unavailable/);
    await assert.rejects(runBrainAnalysis("/repo"), /Brain analysis IPC is unavailable/);
    await assert.rejects(cancelBrainAnalysis("/repo"), /Brain analysis IPC is unavailable/);
  });
});

test("parseBrainAnalysisStatus and parseBrainAnalysisAdmission support blocked privacy states and typed reasons", () => {
  const blockedStatus = parseBrainAnalysisStatus({
    workspacePath: "/repo",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: true,
    unavailableReason: null,
    privacyBlockedReason: "privacy_awaiting_acknowledgement",
    backgroundPrivacyBlockedReason: "privacy_changed_route_or_scope",
    bundleVersion: "brain-5",
    run: {
      id: "brain-run-blocked",
      state: "blocked",
      isManual: true,
      provider: "codex",
      model: "gpt-5.4",
      startedAt: "2026-12-07T10:00:00Z",
      completedAt: "2026-12-07T10:00:05Z",
      blockedReason: "privacy_discarded_after_send",
    },
    latestSnapshot: null,
    previousSnapshot: null,
    snapshots: [],
  }, "/repo");

  assert.equal(blockedStatus.privacyBlockedReason, "privacy_awaiting_acknowledgement");
  assert.equal(blockedStatus.backgroundPrivacyBlockedReason, "privacy_changed_route_or_scope");
  assert.equal(blockedStatus.run?.state, "blocked");
  assert.equal(blockedStatus.run?.blockedReason, "privacy_discarded_after_send");
  assert.equal(blockedStatus.run?.error, null);

  assert.deepEqual(
    parseBrainAnalysisAdmission({
      outcome: "blocked",
      reason: "Review and approve Taskmaster authorization first.",
      blockedReason: "privacy_awaiting_acknowledgement",
    }),
    {
      outcome: "blocked",
      runId: null,
      reason: "Review and approve Taskmaster authorization first.",
      blockedReason: "privacy_awaiting_acknowledgement",
    },
  );
});

test("parseBrainAnalysisStatus parses focused run fields and focusBrainAnalysis calls preload bridge", async () => {
  const focusedStatus = parseBrainAnalysisStatus({
    workspacePath: "/repo",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    backgroundEnabled: false,
    bundleVersion: "brain-5",
    run: {
      id: "brain-run-focused",
      state: "succeeded",
      isManual: true,
      provider: "codex",
      model: "gpt-5.4",
      startedAt: "2026-12-07T10:00:00Z",
      completedAt: "2026-12-07T10:00:15Z",
      focusConceptId: "context-discovery",
      focusSnapshotId: "snap-1",
      outcomeNote: "Already addressed in README.md.",
      publishedRecommendationIds: ["rec-focused-1"],
    },
    snapshots: [],
  }, "/repo");

  assert.equal(focusedStatus.run?.focusConceptId, "context-discovery");
  assert.equal(focusedStatus.run?.focusSnapshotId, "snap-1");
  assert.equal(focusedStatus.run?.outcomeNote, "Already addressed in README.md.");
  assert.deepEqual(focusedStatus.run?.publishedRecommendationIds, ["rec-focused-1"]);

  const seen: Array<{ ws: string; req: { snapshotId: string; conceptId: string } }> = [];
  await withWindowOrkworks(
    {
      focusBrainAnalysis: async (ws, req) => {
        seen.push({ ws, req });
        return { outcome: "started", runId: "brain-run-focused" };
      },
    },
    async () => {
      const admission = await focusBrainAnalysis("/repo", {
        snapshotId: "snap-1",
        conceptId: "context-discovery",
      });
      assert.equal(admission.outcome, "started");
      assert.equal(admission.runId, "brain-run-focused");
    },
  );
  assert.deepEqual(seen, [{ ws: "/repo", req: { snapshotId: "snap-1", conceptId: "context-discovery" } }]);

  await withWindowOrkworks({}, async () => {
    await assert.rejects(
      focusBrainAnalysis("/repo", { snapshotId: "snap-1", conceptId: "context-discovery" }),
      /Brain analysis IPC is unavailable/,
    );
  });
});
