import test from "node:test";
import assert from "node:assert/strict";

import {
  activityLabel,
  attentionBadgeText,
  attentionProvenance,
  changesMenuText,
  gitDirtyState,
  enrichmentNotice,
  fileCountLabel,
  gitSourceLabel,
  recordedGitPath,
  sessionStateLabel,
} from "../src/sessionDetailPresentation.ts";
import type { ManagedWorktreeInfo, SessionInfo } from "../src/api.ts";

const NOW = new Date("2026-12-13T12:00:00Z");

function worktree(overrides: Partial<ManagedWorktreeInfo>): ManagedWorktreeInfo {
  return { root: "/wt/managed", branch: "b", baseRef: "main", cleanupStatus: "active", ...overrides } as ManagedWorktreeInfo;
}

test("activityLabel names the timestamp that supplied the displayed activity, in precedence order", () => {
  const s = { lastOutputAt: "o", lastActivityAt: "a", peonLastInference: "p" };
  assert.equal(activityLabel({ usageLimitLatchedAt: "q" }, "q"), "Quota detected");
  assert.equal(activityLabel(s, "o"), "Last output");
  assert.equal(activityLabel(s, "a"), "Last activity");
  assert.equal(activityLabel(s, "p"), "Last Peon observation");
  assert.equal(activityLabel(s, "c"), "Created");
  // Equal timestamps resolve to the earliest branch, as before.
  assert.equal(activityLabel({ lastOutputAt: "t", lastActivityAt: "t" }, "t"), "Last output");
  assert.equal(activityLabel({}, undefined), "Last output");
});

test("recordedGitPath prefers the removed worktree root, then binding, repo and managed roots", () => {
  assert.equal(recordedGitPath({ managedWorktree: worktree({ cleanupStatus: "removed" }), repoRoot: "/repo" }), "/wt/managed");
  assert.equal(recordedGitPath({ worktreeBinding: { root: "/bound" } as SessionInfo["worktreeBinding"], repoRoot: "/repo" }), "/bound");
  assert.equal(recordedGitPath({ repoRoot: "/repo", managedWorktree: worktree({}) }), "/repo");
  assert.equal(recordedGitPath({ managedWorktree: worktree({}) }), "/wt/managed");
  assert.equal(recordedGitPath({}), undefined);
});

test("gitSourceLabel never attributes the launch-directory fallback to a Git source", () => {
  assert.equal(gitSourceLabel({ gitContextSource: "agent" }, undefined), "Launch directory (Git location unavailable)");
  assert.equal(gitSourceLabel({ worktreeBinding: {} as SessionInfo["worktreeBinding"] }, "/p"), "Recorded worktree binding");
  assert.match(
    gitSourceLabel({ worktreeBinding: {} as SessionInfo["worktreeBinding"], gitContextSource: "agent" }, "/p"),
    /\S/,
  );
  assert.equal(gitSourceLabel({ repoRoot: "/r" }, "/r"), "Repository location");
  assert.match(gitSourceLabel({ repoRoot: "/r", gitContextSource: "agent" }, "/r"), /^Git root from /);
  assert.equal(gitSourceLabel({ managedWorktree: worktree({}) }, "/wt"), "Recorded managed worktree");
});

test("attentionBadgeText reports capped age, inheritance, reset hint and the pending capacity check", () => {
  const detected = new Date(NOW.getTime() - 60 * 60 * 1000).toISOString();
  const capped = { usageLimitLatchedAt: detected, usageLimitResetHint: "resets 5pm" };
  const plain = attentionBadgeText({}, "working", undefined, NOW);
  assert.ok(plain.length > 0);
  assert.ok(!plain.includes("Checking capacity"));
  const withHint = attentionBadgeText(capped, "capped", undefined, NOW);
  assert.match(withHint, /^Capped · detected /);
  assert.ok(withHint.endsWith(" · resets 5pm"));
  const inherited = attentionBadgeText({ ...capped, usageLimitInherited: true }, "capped", undefined, NOW);
  assert.ok(inherited.endsWith(" · resets 5pm · inherited from another session"));
  const inheritedNoHint = attentionBadgeText({ usageLimitLatchedAt: detected, usageLimitInherited: true }, "capped", undefined, NOW);
  assert.ok(inheritedNoHint.endsWith(" · inherited from another session"));
  const pending = attentionBadgeText({ ...capped, capacityCheckPending: true }, "capped", undefined, NOW);
  assert.ok(pending.endsWith(" · Checking capacity"));
  // Inheritance is only meaningful while capped.
  assert.ok(!attentionBadgeText({ usageLimitInherited: true }, "working", undefined, NOW).includes("inherited"));
});

test("sessionStateLabel, enrichmentNotice and fileCountLabel keep their exact wording", () => {
  assert.equal(sessionStateLabel("archived"), "Archived");
  assert.equal(sessionStateLabel("closed"), "Closed");
  assert.equal(sessionStateLabel("active"), "Active");
  assert.equal(sessionStateLabel("other" as never), "Unavailable");
  assert.equal(enrichmentNotice("pending"), "Checking Git and documents…");
  assert.equal(enrichmentNotice("unavailable"), "Some Git or document information is unavailable");
  assert.equal(enrichmentNotice("stale"), "Git and document information may be out of date");
  assert.equal(fileCountLabel(1), "1 file");
  assert.equal(fileCountLabel(0), "0 files");
  assert.equal(fileCountLabel(12), "12 files");
});

test("attentionProvenance drops the source for a user-set Capped state and otherwise prefers attention data", () => {
  const both = { attentionSource: "peon", attentionConfidence: 0.5, metadataSource: "hook", metadataConfidence: 0.9 } as never;
  assert.deepEqual(attentionProvenance({ ...(both as object), attentionSource: "user" } as never, "capped"), { tag: undefined, confidence: undefined });
  assert.deepEqual(attentionProvenance({ ...(both as object), attentionSource: "user" } as never, "working"), { tag: "user", confidence: 0.5 });
  assert.deepEqual(attentionProvenance(both, "capped"), { tag: "peon", confidence: 0.5 });
  assert.deepEqual(
    attentionProvenance({ metadataSource: "hook", metadataConfidence: 0.9 } as never, "working"),
    { tag: "hook", confidence: 0.9 },
  );
});

test("changesMenuText and gitDirtyState cover removed, available and unavailable Git context", () => {
  assert.deepEqual(changesMenuText(true, true, "feat"), {
    title: "Managed worktree was removed on archive; Git branch feat is preserved in the repository.",
    description: "Worktree removed on archive",
  });
  assert.match(changesMenuText(false, true, undefined).title, /Git branch  is preserved/);
  assert.deepEqual(changesMenuText(true, false, "x"), {
    title: "Inspect this worktree and committed branch changes",
    description: "Worktree and branch diff",
  });
  assert.deepEqual(changesMenuText(false, false, "x"), {
    title: "No available Git context for this session",
    description: "Git context unavailable",
  });
  assert.equal(gitDirtyState({ dirty: true }, true), "dirty");
  assert.equal(gitDirtyState({ dirty: false }, true), "clean");
  assert.equal(gitDirtyState({ dirty: null as never }, true), "unknown");
  assert.equal(gitDirtyState({ dirty: true }, false), "unknown");
});
