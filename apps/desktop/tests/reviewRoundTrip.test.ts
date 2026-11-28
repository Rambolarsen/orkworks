import test from "node:test";
import assert from "node:assert/strict";
import {
  clearRoundTrip,
  createRoundTripState,
  deriveRoundTripScope,
  enterChangesFromReview,
  enterReviewFromChanges,
  evaluateChangesBaseReturn,
  evaluateChangesCaptureReturn,
  evaluateChangesPatchReturn,
  evaluateReviewReturn,
  invalidateRoundTripForScopeChange,
  requiredRevealedRows,
  syncRoundTripScope,
  type ChangesReadingPosition,
  type ReviewReadingPosition,
  type RoundTripScope,
} from "../src/reviewRoundTrip.ts";
import type { GitChangeBases, GitChangesCapture } from "../src/gitChangesTypes.ts";

const baseScope: RoundTripScope = {
  workspaceGeneration: 1,
  sessionId: "sess-1",
  worktree: "/repo",
  branch: "feature-a",
};

const sampleReviewPosition: ReviewReadingPosition = {
  kind: "implementation",
  selectionId: "sel-plan-1",
  contentDigest: "digest-plan-1",
  anchor: {
    blockIndex: 6,
    blockTag: "P",
    blockText: "Requirement 6: restore paragraph position",
    offsetFraction: 0.25,
  },
};

const sampleChangesPosition: ChangesReadingPosition = {
  worktree: "/repo",
  branch: "feature-a",
  comparison: "branch",
  baseRef: "refs/heads/main",
  commitOid: null,
  baselineOid: "1111111111111111",
  baseOid: "2222222222222222",
  headOid: "3333333333333333",
  filter: "src/",
  diffMode: "split",
  selectedFile: { path: "src/second.ts", oldPath: "src/old-second.ts" },
  patch: "@@ -1,3 +1,4 @@\n context\n+added line\n",
  revealedRows: 2000,
  anchor: {
    rowIndex: 1050,
    mode: "split",
    rowText: "added line",
    offsetFraction: 0.1,
    scrollLeft: 48,
  },
};

function makeCapture(overrides: Partial<GitChangesCapture> = {}): GitChangesCapture {
  return {
    snapshotId: "snap-fresh",
    sessionId: "sess-1",
    worktree: "/repo",
    branch: "feature-a",
    comparison: "branch",
    baseRef: "refs/heads/main",
    baseOid: "2222222222222222",
    baselineOid: "1111111111111111",
    headOid: "3333333333333333",
    commitOid: null,
    commitKind: null,
    commitSubject: null,
    commitParentCount: null,
    commits: [],
    commitsLimited: false,
    capturedAt: "2026-11-26T20:00:00Z",
    partial: false,
    notice: null,
    files: [
      { id: "f1", path: "src/first.ts", oldPath: null, status: "Modified", additions: 2, deletions: 1, notice: null },
      { id: "f2", path: "src/second.ts", oldPath: "src/old-second.ts", status: "Renamed", additions: 1, deletions: 0, notice: null },
    ],
    ...overrides,
  };
}

test("deriveRoundTripScope uses effective worktree binding before repoRoot and cwd", () => {
  assert.deepEqual(
    deriveRoundTripScope(3, {
      id: "s1",
      cwd: "/cwd",
      repoRoot: "/repo",
      worktreeBinding: { root: "/wt", commonDir: "/repo/.git" },
      branch: "b1",
      planDocuments: { branch: "plan-branch", sharedSessions: 1, steps: [] },
    }),
    { workspaceGeneration: 3, sessionId: "s1", worktree: "/wt", branch: "plan-branch" },
  );
  assert.equal(deriveRoundTripScope(3, null), null);
});

test("direct Review <-> Changes switches preserve at most one pair of positions", () => {
  let state = createRoundTripState();
  const toChanges = enterChangesFromReview(state, baseScope, sampleReviewPosition);
  state = toChanges.state;
  assert.equal(toChanges.restoreChanges, null);
  assert.equal(toChanges.resetNotice, null);
  assert.deepEqual(state.review, sampleReviewPosition);

  const toReview = enterReviewFromChanges(state, baseScope, sampleChangesPosition);
  state = toReview.state;
  assert.deepEqual(toReview.restoreReview, sampleReviewPosition);
  assert.equal(toReview.resetNotice, null);
  assert.deepEqual(state.changes, sampleChangesPosition);

  const backToChanges = enterChangesFromReview(state, baseScope, sampleReviewPosition);
  assert.deepEqual(backToChanges.restoreChanges, sampleChangesPosition);
  assert.equal(backToChanges.resetNotice, null);
});

test("clearRoundTrip ends the pair so a later open starts fresh without a reset notice", () => {
  const { state } = enterChangesFromReview(createRoundTripState(), baseScope, sampleReviewPosition);
  const cleared = clearRoundTrip();
  assert.equal(cleared.scope, null);
  assert.equal(cleared.review, null);
  assert.equal(cleared.changes, null);
  assert.equal(cleared.pendingResetNotice, null);
  assert.notEqual(state.review, null);
});

test("branch or effective worktree change discards both positions and queues one reset notice", () => {
  let state = enterChangesFromReview(createRoundTripState(), baseScope, sampleReviewPosition).state;
  state = enterReviewFromChanges(state, baseScope, sampleChangesPosition).state;

  const branchChanged = syncRoundTripScope(state, { ...baseScope, branch: "feature-b" });
  assert.equal(branchChanged.review, null);
  assert.equal(branchChanged.changes, null);
  assert.match(branchChanged.pendingResetNotice ?? "", /Branch changed.*feature-a.*feature-b/i);

  const nextSwitch = enterChangesFromReview(branchChanged, { ...baseScope, branch: "feature-b" }, sampleReviewPosition);
  assert.equal(nextSwitch.restoreChanges, null);
  assert.match(nextSwitch.resetNotice ?? "", /Branch changed/i);
  assert.equal(nextSwitch.state.pendingResetNotice, null);

  // Without any newly saved position, a subsequent location change updates scope silently.
  const silentMove = syncRoundTripScope(nextSwitch.state, {
    ...baseScope,
    branch: "feature-b",
    worktree: "/repo-quiet-wt",
  });
  assert.equal(silentMove.pendingResetNotice, null);

  // Once a fresh position is saved, a worktree change discards it and explains the reset.
  const freshScope = { ...baseScope, branch: "feature-b", worktree: "/repo-quiet-wt" };
  const withFreshSaved = enterChangesFromReview(silentMove, freshScope, sampleReviewPosition).state;
  const worktreeChanged = syncRoundTripScope(withFreshSaved, {
    ...freshScope,
    worktree: "/repo-other-wt",
  });
  assert.equal(worktreeChanged.review, null);
  assert.equal(worktreeChanged.changes, null);
  assert.match(worktreeChanged.pendingResetNotice ?? "", /worktree changed/i);
});

test("workspace generation or session change clears the round trip silently", () => {
  const state = enterChangesFromReview(createRoundTripState(), baseScope, sampleReviewPosition).state;
  const newGen = syncRoundTripScope(state, { ...baseScope, workspaceGeneration: 2 });
  assert.equal(newGen.scope, null);
  assert.equal(newGen.pendingResetNotice, null);

  const newSession = syncRoundTripScope(state, { ...baseScope, sessionId: "sess-2" });
  assert.equal(newSession.scope, null);
  assert.equal(newSession.pendingResetNotice, null);
});

test("invalidateRoundTripForScopeChange discards both positions and preserves reason", () => {
  let state = enterChangesFromReview(createRoundTripState(), baseScope, sampleReviewPosition).state;
  state = enterReviewFromChanges(state, baseScope, sampleChangesPosition).state;
  const invalidated = invalidateRoundTripForScopeChange(
    state,
    { ...baseScope, branch: "feature-b" },
    "Branch changed.",
  );
  assert.equal(invalidated.review, null);
  assert.equal(invalidated.changes, null);
  assert.equal(invalidated.pendingResetNotice, "Branch changed.");
});

test("evaluateReviewReturn restores only when kind, selectionId, and contentDigest all match", () => {
  assert.deepEqual(
    evaluateReviewReturn(sampleReviewPosition, {
      kind: "implementation",
      selectionId: "sel-plan-1",
      artifactId: "digest-plan-1",
    }),
    { action: "restore", reason: null },
  );

  const replacedContent = evaluateReviewReturn(sampleReviewPosition, {
    kind: "implementation",
    selectionId: "sel-plan-1",
    artifactId: "digest-plan-2",
  });
  assert.equal(replacedContent.action, "reset-replaced");
  assert.match(replacedContent.reason ?? "", /document changed/i);

  const replacedSelection = evaluateReviewReturn(sampleReviewPosition, {
    kind: "implementation",
    selectionId: "sel-plan-2",
    artifactId: "digest-plan-1",
  });
  assert.equal(replacedSelection.action, "reset-replaced");

  const legacyPosition: ReviewReadingPosition = {
    kind: undefined,
    selectionId: undefined,
    contentDigest: "legacy-digest-1",
    anchor: sampleReviewPosition.anchor,
  };
  assert.deepEqual(
    evaluateReviewReturn(legacyPosition, {
      kind: undefined,
      selectionId: undefined,
      artifactId: "legacy-digest-1",
    }),
    { action: "restore", reason: null },
  );
});

test("evaluateChangesBaseReturn requires a new base selection when the saved base is missing", () => {
  const bases: GitChangeBases = {
    refs: ["refs/heads/main", "refs/heads/release"],
    defaultRef: "refs/heads/main",
    limited: false,
    unavailableReason: null,
  };
  assert.deepEqual(evaluateChangesBaseReturn(sampleChangesPosition, bases), {
    action: "capture",
    baseRef: "refs/heads/main",
    reason: null,
  });

  const missing = evaluateChangesBaseReturn(sampleChangesPosition, {
    ...bases,
    refs: ["refs/heads/release"],
    defaultRef: "refs/heads/release",
  });
  assert.equal(missing.action, "reset-missing-base");
  assert.equal(missing.baseRef, "");
  assert.match(missing.reason ?? "", /base branch.*no longer available/i);
});

test("evaluateChangesCaptureReturn validates worktree, branch, endpoints, and rename identity", () => {
  assert.deepEqual(evaluateChangesCaptureReturn(sampleChangesPosition, makeCapture()), {
    action: "load-patch",
    selectedPath: "src/second.ts",
    endpointsMatch: true,
    reason: null,
  });

  const branchMoved = evaluateChangesCaptureReturn(
    sampleChangesPosition,
    makeCapture({ branch: "feature-b" }),
  );
  assert.equal(branchMoved.action, "reset-scope");
  assert.match(branchMoved.reason ?? "", /Branch changed/i);

  const renamedDifferently = evaluateChangesCaptureReturn(
    sampleChangesPosition,
    makeCapture({
      files: [
        { id: "f2", path: "src/second.ts", oldPath: "src/different-old.ts", status: "Renamed", additions: 1, deletions: 0, notice: null },
      ],
    }),
  );
  assert.equal(renamedDifferently.action, "reset-file-changed");
  assert.equal(renamedDifferently.selectedPath, "src/second.ts");
  assert.match(renamedDifferently.reason ?? "", /changed/i);

  const missingFile = evaluateChangesCaptureReturn(
    sampleChangesPosition,
    makeCapture({
      files: [
        { id: "f1", path: "src/first.ts", oldPath: null, status: "Modified", additions: 2, deletions: 1, notice: null },
      ],
    }),
  );
  assert.equal(missingFile.action, "reset-missing-file");
  assert.equal(missingFile.selectedPath, null);
  assert.match(missingFile.reason ?? "", /no longer in this comparison/i);

  const commitMismatch = evaluateChangesCaptureReturn(
    { ...sampleChangesPosition, commitOid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
    makeCapture({ commitOid: null }),
  );
  assert.equal(commitMismatch.action, "load-patch");
  assert.equal(commitMismatch.endpointsMatch, false);
});

test("evaluateChangesPatchReturn detects uncommitted patch edits even when HEAD stays fixed", () => {
  const unchanged = evaluateChangesPatchReturn(
    sampleChangesPosition,
    true,
    sampleChangesPosition.patch ?? "",
  );
  assert.deepEqual(unchanged, {
    action: "restore",
    revealedRows: 2000,
    reason: null,
  });

  const modifiedPatch = evaluateChangesPatchReturn(
    sampleChangesPosition,
    true,
    "@@ -1,3 +1,4 @@\n context\n+different edit\n",
  );
  assert.equal(modifiedPatch.action, "reset-patch-changed");
  assert.equal(modifiedPatch.revealedRows, 1000);
  assert.match(modifiedPatch.reason ?? "", /patch changed/i);

  const movedEndpoints = evaluateChangesPatchReturn(
    sampleChangesPosition,
    false,
    sampleChangesPosition.patch ?? "",
  );
  assert.equal(movedEndpoints.action, "reset-patch-changed");
});

test("requiredRevealedRows rounds up to 1000-row display batches", () => {
  assert.equal(requiredRevealedRows(0, 1000), 1000);
  assert.equal(requiredRevealedRows(999, 1000), 1000);
  assert.equal(requiredRevealedRows(1000, 1000), 2000);
  assert.equal(requiredRevealedRows(1050, 1000), 2000);
  assert.equal(requiredRevealedRows(250, 3000), 3000);
});
