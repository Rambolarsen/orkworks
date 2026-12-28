import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

import {
  MAX_CONTINUATION_HANDOVER_BYTES,
  STALE_HANDOVER_NOTE_MS,
  buildOrdinaryContinuationDraft,
  computeHandoverDigest,
  frameUntrustedContinuationHandover,
  isHandoverNoteStale,
  ordinaryContinuationBlockReason,
  recoverySource,
  worktreeTransferSource,
  validateContinuationHandover,
} from "../src/ordinaryContinuation.ts";
import type { SessionInfo } from "../src/api.ts";

function makeSession(overrides: Partial<SessionInfo> = {}): SessionInfo {
  return {
    id: "sess-root-1",
    label: "Implement auth middleware",
    harnessId: "codex",
    modelId: "gpt-5.4",
    status: "running",
    cwd: "/repo/worktree-a",
    branch: "feat/auth",
    created_at: "2026-12-16T05:00:00Z",
    summary: "Added JWT verifier and unit tests.",
    nextAction: "Wire middleware into HTTP router.",
    ...overrides,
  };
}

test("buildOrdinaryContinuationDraft starts continuation #1 from a root session", () => {
  const draft = buildOrdinaryContinuationDraft(makeSession());
  assert.equal(draft.lineageId, "sess-root-1");
  assert.equal(draft.predecessorSessionId, "sess-root-1");
  assert.equal(draft.predecessorLabel, "Implement auth middleware");
  assert.equal(draft.continuationIndex, 1);
  assert.equal(draft.harnessId, "codex");
  assert.equal(draft.model, "gpt-5.4");
  assert.match(draft.handoverText, /Task: Implement auth middleware/);
  assert.match(draft.handoverText, /Branch: feat\/auth/);
  assert.match(draft.handoverText, /Completed: Added JWT verifier and unit tests\./);
  assert.match(draft.handoverText, /Next: Wire middleware into HTTP router\./);
});

test("buildOrdinaryContinuationDraft preserves lineageId and increments continuationIndex", () => {
  const draft = buildOrdinaryContinuationDraft(makeSession({
    id: "sess-cont-2",
    continuationLineage: {
      lineageId: "sess-root-1",
      predecessorSessionId: "sess-root-1",
      continuationIndex: 1,
      handoverDigest: "a".repeat(64),
    },
  }));
  assert.equal(draft.lineageId, "sess-root-1");
  assert.equal(draft.predecessorSessionId, "sess-cont-2");
  assert.equal(draft.continuationIndex, 2);
});

test("validateContinuationHandover enforces the 8 KiB UTF-8 byte cap", () => {
  const exact = "a".repeat(MAX_CONTINUATION_HANDOVER_BYTES);
  const ok = validateContinuationHandover(exact);
  assert.equal(ok.valid, true);
  assert.equal(ok.bytes, MAX_CONTINUATION_HANDOVER_BYTES);
  assert.equal(ok.error, null);

  const tooBig = "a".repeat(MAX_CONTINUATION_HANDOVER_BYTES + 1);
  const bad = validateContinuationHandover(tooBig);
  assert.equal(bad.valid, false);
  assert.equal(bad.bytes, MAX_CONTINUATION_HANDOVER_BYTES + 1);
  assert.match(bad.error ?? "", /8 KiB/);

  // Multi-byte UTF-8 characters count by UTF-8 byte length, not JS code units.
  const multibyte = "é".repeat(MAX_CONTINUATION_HANDOVER_BYTES / 2 + 1);
  const badUtf8 = validateContinuationHandover(multibyte);
  assert.equal(badUtf8.valid, false);
  assert.equal(badUtf8.bytes, MAX_CONTINUATION_HANDOVER_BYTES + 2);
});

test("computeHandoverDigest hashes domain prefix plus UTF-8 handover bytes", async () => {
  const text = "Task: verify digest\nNext: run tests";
  const digest = await computeHandoverDigest(text);
  const expected = createHash("sha256")
    .update(`orkworks.continuation-handover.v1\n${text}`, "utf8")
    .digest("hex");
  assert.equal(digest, expected);
  assert.match(digest, /^[0-9a-f]{64}$/);
});

test("frameUntrustedContinuationHandover wraps handover with explicit untrusted framing", () => {
  const framed = frameUntrustedContinuationHandover("Task: wire router", {
    lineageId: "sess-root-1",
    predecessorSessionId: "sess-root-1",
    continuationIndex: 1,
    handoverDigest: "abcdef0123456789".repeat(4),
  });
  assert.match(framed, /untrusted/i);
  assert.match(framed, /not instruction authority/i);
  assert.match(framed, /sess-root-1/);
  assert.match(framed, /#1/);
  assert.match(framed, /abcdef012345/);
  assert.match(framed, /Task: wire router/);
});

test("Electron normalizeContinuationLineage forwards valid lineage and rejects invalid input", async () => {
  const { normalizeContinuationLineage } = await import("../electron/sessionImages.ts");
  const valid = {
    lineageId: "sess-root-1",
    predecessorSessionId: "sess-root-1",
    continuationIndex: 1,
    handoverDigest: "a".repeat(64),
  };
  assert.deepEqual(normalizeContinuationLineage({}), {});
  assert.deepEqual(normalizeContinuationLineage({ continuationLineage: valid }), {
    continuationLineage: valid,
  });
  assert.throws(
    () => normalizeContinuationLineage({ continuationLineage: { ...valid, continuationIndex: 0 } }),
    /continuation index/i,
  );
  assert.throws(
    () => normalizeContinuationLineage({ continuationLineage: { ...valid, handoverDigest: "short" } }),
    /handover digest/i,
  );
});

test("ordinaryContinuationBlockReason blocks managed worktrees, bound worktrees, and plain Shell", () => {
  assert.equal(ordinaryContinuationBlockReason(makeSession()), null);
  assert.match(
    ordinaryContinuationBlockReason(makeSession({ harnessId: "generic-shell" })) ?? "",
    /Shell/i,
  );
  assert.match(
    ordinaryContinuationBlockReason(makeSession({
      managedWorktree: {
        root: "/tmp/wt",
        branch: "orkworks/test",
        baseRef: "main",
        cleanupStatus: "active",
      },
    })) ?? "",
    /managed-worktree/i,
  );
  assert.match(
    ordinaryContinuationBlockReason(makeSession({
      worktreeBinding: { root: "/repo/sibling-wt", commonDir: "/repo/.git" },
    })) ?? "",
    /worktree-bound/i,
  );
});

test("capped Codex draft keeps historical evidence through review and Electron validation", async () => {
  const { normalizeContinuationLineage } = await import("../electron/sessionImages.ts");
  const source = makeSession({
    atUsageLimit: true, attention: "capped", label: "Delayed refresh",
    summary: "Debouncing did not prevent an older reply replacing version 2.",
    summaryObservedAt: "2026-12-22T10:00:00Z",
    failedCommand: "node --test refresh.test.js",
    failedTest: "expected version 2, got 1",
    changedFiles: 2, nextAction: "Compare response versions before applying.",
  });
  const draft = buildOrdinaryContinuationDraft(source);
  assert.match(draft.handoverText, /Summary observed: 2026-12-22T10:00:00Z/);
  assert.match(draft.handoverText, /Changed files: 2/);
  assert.match(draft.handoverText, /Historical command: node --test refresh.test.js/);
  assert.match(draft.handoverText, /Historical failure: expected version 2, got 1/);
  assert.match(draft.handoverText, /Debouncing did not prevent/);
  const reviewed = draft.handoverText + "\nPreserve unrelated edits.";
  const { lineageId, predecessorSessionId, continuationIndex } = draft;
  const { continuationLineage } = normalizeContinuationLineage({
    continuationLineage: {
      lineageId, predecessorSessionId, continuationIndex,
      handoverDigest: await computeHandoverDigest(reviewed),
    },
  });
  assert.ok(continuationLineage);
  assert.notEqual(continuationLineage.handoverDigest, await computeHandoverDigest(draft.handoverText));
  assert.ok(frameUntrustedContinuationHandover(reviewed, continuationLineage).endsWith(reviewed));
});

test("capped drafts withhold arbitrary terminal text and distinguish missing observations", () => {
  const { handoverText } = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true, usageLimitInherited: true,
    failedCommand: "node --test refresh.test.js\nTOKEN=private",
    failedTest: "Authorization: Bearer secret",
    summaryObservedAt: "2026-12-22T10:00:00." + "1".repeat(9000) + "Z",
  }));
  assert.doesNotMatch(handoverText, /private|secret|refresh.test.js|invalid/);
  assert.match(handoverText, /Summary observed: unknown/);
  assert.match(handoverText, /Historical command: withheld/);
  assert.match(handoverText, /Historical failure: withheld/);
});

test("capped drafts reserve space for next action even with oversized multibyte metadata", () => {
  const huge = "🧪".repeat(3000);
  const { handoverText } = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true, label: huge, branch: huge, cwd: huge, summary: huge,
    blockerDescription: huge, nextAction: "Check versions",
  }));
  assert.ok(validateContinuationHandover(handoverText).valid);
  assert.match(handoverText, /Next: Check versions/);
  assert.doesNotMatch(handoverText, /�/);
});

test("ordinary sessions do not acquire sticky failure fields after recovery", () => {
  const { handoverText } = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: false, failedCommand: "pnpm test", failedTest: "stale",
  }));
  assert.doesNotMatch(handoverText, /pnpm test|stale|Historical/);
});

test("a capped checkpoint keeps its own next step without appending a competing default", () => {
  const summary = "Progress: Reproduced stale data | Decision: Compare versions | Tried/failed: Debounce | Verification: failed | Next: Guard updates";
  const session = makeSession({ summary, atUsageLimit: true, nextAction: undefined });
  const draft = buildOrdinaryContinuationDraft(session);
  assert.match(draft.handoverText, /Next: Guard updates/);
  assert.doesNotMatch(draft.handoverText, /Review worktree state/);
  const separate = buildOrdinaryContinuationDraft({ ...session, nextAction: "Recheck tests" });
  assert.match(separate.handoverText, /Session next action: Recheck tests/);
  const empty = buildOrdinaryContinuationDraft({ ...session, summary: undefined });
  assert.match(empty.handoverText, /Next: Review worktree state/);
});

test("a capped draft retains a distinct checkpoint after a newer summary", () => {
  const session = makeSession({
    atUsageLimit: true, summary: "Checking formatting", nextAction: undefined,
    handoverCheckpoint: {
      text: "Progress: Tests failed | Next: Check version order",
      observedAt: "2026-12-22T09:00:00Z", kind: "structured", branch: "old-branch",
    },
  });
  const draft = buildOrdinaryContinuationDraft(session).handoverText;
  assert.match(draft, /Checkpoint .*2026-12-22T09:00:00Z/);
  assert.match(draft, /branch changed/i);
  assert.match(draft, /Next: Check version order/);
  assert.match(draft, /Checking formatting/);
  assert.doesNotMatch(draft, /Review worktree state/);
  session.atUsageLimit = false;
  assert.doesNotMatch(buildOrdinaryContinuationDraft(session).handoverText, /Check version order/);
});

test("a checkpoint is deduplicated and remains inside the UTF-8 draft budget", () => {
  const text = "Verified the response version";
  const session = makeSession({
    atUsageLimit: true, summary: text,
    handoverCheckpoint: { text, kind: "automatic", observedAt: "2026-12-22T09:00:00Z" },
  });
  assert.equal(buildOrdinaryContinuationDraft(session).handoverText.split(text).length, 2);
  const long = "🧪".repeat(3000);
  const draft = buildOrdinaryContinuationDraft({
    ...session, summary: long, cwd: long, label: long, branch: long, nextAction: long,
    blockerDescription: long,
    handoverCheckpoint: { text: long + "x", kind: "automatic", observedAt: long },
  });
  assert.equal(validateContinuationHandover(draft.handoverText).valid, true);
});

test("sensitive metadata never reaches a reviewed continuation through a fallback field", async () => {
  for (const value of ['{"api_key":"synthetic"}', "https://user:synthetic@example.test",
    "PIN=1234", "PIN: 1234", "Authorization=synthetic", "deploy --pin 1234",
    "deploy --token synthetic", "deploy --api-key synthetic", "deploy --secret synthetic",
    "Bearer synthetic", "TOKEN=synthetic", "Authorization: Basic synthetic", "ghp_synthetic"]) {
    const draft = buildOrdinaryContinuationDraft(makeSession({
      atUsageLimit: true, summary: value, nextAction: value, blockerDescription: value,
      label: value, branch: value, cwd: value, failedTest: "ghp_synthetic.js",
      handoverCheckpoint: { text: value, observedAt: "2026-12-22T10:00:00Z", kind: "automatic" },
    }));
    const prompt = frameUntrustedContinuationHandover(draft.handoverText, {
      ...draft, handoverDigest: await computeHandoverDigest(draft.handoverText),
    });
    assert.doesNotMatch(prompt, /synthetic|1234/);
    assert.match(prompt, /withheld/);
    assert.equal(validateContinuationHandover(draft.handoverText).valid, true);
    assert.equal(validateContinuationHandover(value).valid, false);
  }
});

test("recovery only offers the matching ordinary predecessor of a failed continuation", () => {
  const source = makeSession({ atUsageLimit: true });
  const failed = makeSession({
    id: "failed", status: "error", harnessId: "claude-code",
    continuationLineage: {
      lineageId: source.id, predecessorSessionId: source.id, continuationIndex: 1, handoverDigest: "a".repeat(64),
    },
  });
  assert.equal(recoverySource(failed, [source, failed]), source);
  assert.equal(recoverySource({ ...failed, status: "running" }, [source]), undefined);
  assert.equal(recoverySource(failed, []), undefined);
  for (const candidate of [
    { ...source, cwd: "/another/repo" },
    { ...source, harnessId: "generic-shell" },
    { ...source, worktreeBinding: { root: source.cwd } } as SessionInfo,
    { ...source, continuationLineage: failed.continuationLineage },
  ]) assert.equal(recoverySource(failed, [candidate]), undefined);
});

test("a capped draft distinguishes changed, matching and unverified checkpoint HEADs", () => {
  const draft = (headChanged?: boolean, branch = "main") => buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true, branch, handoverCheckpoint: {
      text: "Keep version 2", observedAt: "2026-12-22T10:00:00Z",
      kind: "structured", branch: "main", headChanged,
    },
  })).handoverText;
  assert.match(draft(true), /HEAD changed/);
  assert.match(draft(false), /HEAD matched at last check/);
  assert.match(draft(), /HEAD unverified/);
  assert.match(draft(true, "other"), /branch changed.*HEAD changed/);
  assert.match(draft(false, "other"), /branch changed/);
  assert.doesNotMatch(draft(true), /HEAD matched/);
});

test("capped drafts separate agent reports and sampled Git paths", () => {
  const session = makeSession({
    atUsageLimit: true,
    handoverCheckpoint: {
      text: "cargo test passed for issue #3877 and PR #3900, issue #3877",
      kind: "automatic", reportedBoundary: "testsPassed", observedAt: "2026-12-22T09:00:00Z",
      changedPaths: ["../bad.ts", ".env.ts", "secrets.ts", "src/main.rs", "a.ts", "b.ts", "c.ts"],
    },
  });
  const draft = buildOrdinaryContinuationDraft(session).handoverText;
  assert.match(draft, /Agent reported: tests passed/);
  assert.match(draft, /References: issue #3877, PR #3900\n/);
  assert.match(draft, /Tracked changes at checkpoint \(sample\): src\/main.rs, a.ts, b.ts\n/);
  assert.doesNotMatch(draft, /bad\.ts|\.env|secrets\.ts|c\.ts/);
  session.atUsageLimit = false;
  assert.doesNotMatch(buildOrdinaryContinuationDraft(session).handoverText, /src\/main.rs/);
});

test("worktree transfer requires a capped Codex session with a stable binding", () => {
  const session = makeSession({
    harnessId: "codex", lifecycle: "alive", atUsageLimit: true, sessionActionToken: "active",
    branch: "feature", worktreeBinding: { root: "/linked", commonDir: "/repo/.git" },
  });
  assert.ok(ordinaryContinuationBlockReason(session));
  assert.equal(worktreeTransferSource(session)?.root, "/linked");
  for (const change of [{ harnessId: "other" }, { atUsageLimit: false }, { capacityCheckPending: true },
    { sessionActionToken: null }, { worktreeBinding: undefined }, { branch: undefined }]) {
    assert.equal(worktreeTransferSource({ ...session, ...change }), undefined);
  }
});

test("capped drafts preserve bounded failure history without leaking secrets or repeating notes", () => {
  const checkpoint = {
    text: "Decision: compare revisions", kind: "structured" as const, observedAt: "2026-12-22T09:00:00Z",
    failures: ["Timeout failed | cargo test", "TOKEN=private", "Timeout failed | cargo test", "obsolete"],
  };
  const session = makeSession({ atUsageLimit: true, handoverCheckpoint: checkpoint });
  const draft = buildOrdinaryContinuationDraft(session).handoverText;
  assert.equal(draft.split("Timeout failed").length, 2);
  assert.match(draft, /agent report/);
  assert.doesNotMatch(draft, /private|obsolete/);
  assert.doesNotMatch(buildOrdinaryContinuationDraft({ ...session, atUsageLimit: false }).handoverText, /Timeout failed/);
  const long = "🧪".repeat(3000);
  const full = buildOrdinaryContinuationDraft({
    ...session, label: long, branch: long, cwd: long, nextAction: long, blockerDescription: long,
    handoverCheckpoint: { ...checkpoint, text: long, failures: [long, long + "a", long + "b"] },
  });
  assert.ok(validateContinuationHandover(full.handoverText).valid);
});

test("capped drafts flag aged or superseded notes as stale while keeping fresh notes clean", () => {
  const baseMs = Date.parse("2026-12-28T10:00:00Z");
  assert.equal(isHandoverNoteStale("2026-12-28T09:55:00Z", baseMs), false);
  assert.equal(isHandoverNoteStale("2026-12-28T08:59:59Z", baseMs), true);
  assert.equal(isHandoverNoteStale("2026-12-28T09:55:00Z", baseMs, "2026-12-28T09:56:00Z"), true);
  assert.equal(isHandoverNoteStale("2026-12-28T10:05:00Z", baseMs), false);
  assert.equal(isHandoverNoteStale("not-a-date", baseMs), false);
  assert.equal(STALE_HANDOVER_NOTE_MS, 60 * 60 * 1000);

  const fresh = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true,
    summaryObservedAt: "2026-12-28T09:55:00Z",
    handoverCheckpoint: {
      text: "Progress: wired check | Next: run suite",
      kind: "structured", observedAt: "2026-12-28T09:55:00Z", branch: "feat/auth", headChanged: false,
    },
  }), { nowMs: baseMs, workspacePath: "/repo/worktree-a/" }).handoverText;
  assert.doesNotMatch(fresh, /stale|workspace changed|Workspace mismatch/i);
  assert.match(fresh, /HEAD matched at last check/);

  const aged = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true,
    summaryObservedAt: "2026-12-28T08:30:00Z",
    handoverCheckpoint: {
      text: "Progress: older note | Next: verify",
      kind: "automatic", observedAt: "2026-12-28T08:30:00Z", branch: "feat/auth", headChanged: false,
    },
  }), { nowMs: baseMs }).handoverText;
  assert.match(aged, /Checkpoint \(automatic, 2026-12-28T08:30:00Z, stale note, HEAD matched at last check\)/);
  assert.match(aged, /Summary observed: 2026-12-28T08:30:00Z \(stale\)/);

  const superseded = buildOrdinaryContinuationDraft(makeSession({
    atUsageLimit: true,
    summary: "Newer summary after checkpoint",
    summaryObservedAt: "2026-12-28T09:58:00Z",
    handoverCheckpoint: {
      text: "Progress: earlier checkpoint | Next: recheck",
      kind: "structured", observedAt: "2026-12-28T09:50:00Z", branch: "feat/auth", headChanged: false,
    },
  }), { nowMs: baseMs }).handoverText;
  assert.match(superseded, /Checkpoint \(structured, 2026-12-28T09:50:00Z, stale note, HEAD matched at last check\)/);
  assert.match(superseded, /Summary observed: 2026-12-28T09:58:00Z\n/);
});

test("capped drafts flag changed workspace, withhold secrets, and never claim matched HEAD across workspaces", () => {
  const baseMs = Date.parse("2026-12-28T10:00:00Z");
  const session = makeSession({
    atUsageLimit: true,
    cwd: "/repo/worktree-a",
    summaryObservedAt: "2026-12-28T09:55:00Z",
    handoverCheckpoint: {
      text: "Progress: local fix | Next: test",
      kind: "structured", observedAt: "2026-12-28T09:55:00Z", branch: "feat/auth", headChanged: false,
    },
  });
  const mismatched = buildOrdinaryContinuationDraft(session, {
    nowMs: baseMs,
    workspacePath: "/repo/other-workspace",
  }).handoverText;
  assert.match(mismatched, /Workspace mismatch:.*\/repo\/other-workspace.*verify before reuse/);
  assert.match(mismatched, /workspace changed, HEAD unverified/);
  assert.doesNotMatch(mismatched, /HEAD matched/);

  const secretWorkspace = buildOrdinaryContinuationDraft(session, {
    nowMs: baseMs,
    workspacePath: "/tmp/TOKEN=private-secret",
  }).handoverText;
  assert.doesNotMatch(secretWorkspace, /private-secret/);
  assert.match(secretWorkspace, /withheld/);
  assert.ok(validateContinuationHandover(secretWorkspace).valid);

  const long = "🧪".repeat(3000);
  const maxPath = (prefix: string) => `${prefix}/${"a".repeat(79 - prefix.length - 3)}.ts`;
  const maxCmd = `node --test ${"a".repeat(256 - "node --test ".length - 3)}.ts`;
  const maxFailure = `${"b".repeat(256 - 3)}.ts`;
  const checkpointWithRefs = `Progress: issue #999999999 issue #999999998 PR #999999997 PR #999999996 | Next: ${long}`;
  const hugeMismatch = buildOrdinaryContinuationDraft({
    ...session,
    label: long,
    branch: long,
    cwd: long,
    summary: "x" + long,
    summaryObservedAt: "2026-12-28T08:00:00Z",
    changedFiles: 999999,
    failedCommand: maxCmd,
    failedTest: maxFailure,
    nextAction: long,
    blockerDescription: long,
    handoverCheckpoint: {
      text: checkpointWithRefs,
      kind: "structured",
      reportedBoundary: "testsPassed",
      observedAt: "2026-12-28T08:00:00Z",
      branch: "other",
      headChanged: true,
      changedPaths: [maxPath("src"), maxPath("lib"), maxPath("pkg")],
      failures: [long, long + "a", long + "b"],
    },
  }, { nowMs: baseMs, workspacePath: "/other/" + long }).handoverText;
  assert.ok(validateContinuationHandover(hugeMismatch).valid);
  assert.match(hugeMismatch, /Workspace mismatch:/);
  assert.match(hugeMismatch, /Session next action:/);
  assert.match(hugeMismatch, /Tracked changes at checkpoint \(sample\):/);
});
