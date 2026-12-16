import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

import {
  MAX_CONTINUATION_HANDOVER_BYTES,
  buildOrdinaryContinuationDraft,
  computeHandoverDigest,
  frameUntrustedContinuationHandover,
  ordinaryContinuationBlockReason,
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
