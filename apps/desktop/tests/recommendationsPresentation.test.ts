import test from "node:test";
import assert from "node:assert/strict";

import {
  emptyTabMessage,
  extractEvidencePaths,
  fixButtonTitle,
  formatConceptLabel,
  formatElapsed,
  formatProviderLabel,
  formatRelativeTime,
  formatScoreDelta,
  historyBadgeCount,
  inProgressMessage,
  indexActiveRecommendationsByConcept,
  mergeUniqueById,
  orderSnapshotsNewestFirst,
  resolveFocusedRecommendation,
  cardFlags,
  tabForOrigin,
} from "../src/recommendationsPresentation.ts";

const snap = (id: string, completedAt: string, overallScore: number | null = 50) =>
  ({ id, completedAt, overallScore }) as never;

test("labels and relative times", () => {
  assert.equal(formatConceptLabel("context-discovery"), "Context discovery");
  assert.equal(formatProviderLabel(null), "coding tool");
  assert.equal(formatProviderLabel("claude-code"), "Claude Code");
  assert.equal(formatProviderLabel("other"), "other");
  const now = Date.parse("2026-01-02T00:00:00Z");
  assert.equal(formatRelativeTime("2026-01-01T23:59:30Z", now), "just now");
  assert.equal(formatRelativeTime("2026-01-01T23:00:00Z", now), "1h ago");
  assert.equal(formatRelativeTime("bad", now), "bad");
  assert.equal(formatElapsed("2026-01-01T23:58:55Z", now), "1m 05s");
  assert.equal(formatElapsed(null, now), "0s");
});

test("snapshots order newest first, merge extras, and score deltas", () => {
  const a = snap("a", "2026-01-01T00:00:00Z", 40);
  const b = snap("b", "2026-01-02T00:00:00Z", 55);
  const c = snap("c", "2026-01-03T00:00:00Z", 60);
  const ordered = orderSnapshotsNewestFirst({
    snapshots: [a, b],
    previousSnapshot: null,
    latestSnapshot: c,
  } as never);
  assert.deepEqual(ordered.map((item) => item.id), ["c", "b", "a"]);
  assert.deepEqual(orderSnapshotsNewestFirst(null), []);
  assert.equal(formatScoreDelta(b, a, true), "+15 since last run");
  assert.equal(formatScoreDelta(a, b, false), "-15 vs earlier run");
  assert.equal(formatScoreDelta(a, a, true), "No change since last run");
  assert.equal(formatScoreDelta(a, null, true), "First assessment");
  assert.equal(formatScoreDelta(snap("x", "2026-01-01T00:00:00Z", null), a, true), null);
});

test("merge and evidence paths dedupe", () => {
  assert.deepEqual(mergeUniqueById([{ id: "1" }, { id: "1" }, { id: "2" }] as never).map((r) => r.id), ["1", "2"]);
  assert.deepEqual(
    extractEvidencePaths({
      brainAnalysis: { evidencePaths: ["a", "a", ""] },
      repositoryEvidence: [{ path: "a" }, { path: "b" }],
    } as never),
    ["a", "b"],
  );
});

test("tab and card decisions", () => {
  assert.equal(tabForOrigin("observations"), "observations");
  assert.equal(tabForOrigin("cleanup"), "analysis");
  assert.equal(tabForOrigin(null), "analysis");
  assert.match(emptyTabMessage("analysis", false), /Analyze repo/);
  assert.match(emptyTabMessage("observations", false), /Peon/);
  assert.equal(emptyTabMessage("history", true), "History is unavailable on this sidecar.");
  assert.equal(emptyTabMessage("history", false), "No completed or dismissed recommendations yet.");
  assert.equal(historyBadgeCount({ legacyInbox: true, historyLoaded: false, historyTotal: 9, loadedCount: 2 }), 2);
  assert.equal(historyBadgeCount({ legacyInbox: false, historyLoaded: true, historyTotal: 3, loadedCount: 5 }), 5);
  assert.equal(historyBadgeCount({ legacyInbox: false, historyLoaded: false, historyTotal: 3, loadedCount: 5 }), 3);
  assert.match(fixButtonTitle(true, true) ?? "", /unsupported/);
  assert.equal(fixButtonTitle(false, true), undefined);
  assert.match(fixButtonTitle(false, false) ?? "", /Open a live coding-tool session/);
  assert.match(inProgressMessage("accepted"), /awaiting completion/);
  assert.match(inProgressMessage("executing"), /Delivery reserved/);
});

const rec = (id: string, status = "proposed", dedupeKey = "brain:v2:x") =>
  ({ id, status, dedupeKey }) as never;
const origin = (key: string) => (key.startsWith("obs") ? "observations" : "analysis") as never;

test("focused recommendation resolves from lists or a single detail lookup", async () => {
  const fail = () => Promise.reject(new Error("no lookup expected"));
  const active = await resolveFocusedRecommendation({
    focusedId: "a", focusRequestId: "a", mergedActive: [rec("a", "proposed", "obs:1")],
    fetchedHistory: null, fetchDetail: fail, originOf: origin,
  });
  assert.equal(active.tab, "observations");
  const notRequested = await resolveFocusedRecommendation({
    focusedId: "a", focusRequestId: null, mergedActive: [rec("a")],
    fetchedHistory: null, fetchDetail: fail, originOf: origin,
  });
  assert.equal(notRequested.tab, null);
  const inHistory = await resolveFocusedRecommendation({
    focusedId: "h", focusRequestId: "h", mergedActive: [],
    fetchedHistory: [rec("h", "completed")], fetchDetail: fail, originOf: origin,
  });
  assert.equal(inHistory.tab, "history");
  const terminal = await resolveFocusedRecommendation({
    focusedId: "t", focusRequestId: "t", mergedActive: [],
    fetchedHistory: null, fetchDetail: async () => rec("t", "dismissed"), originOf: origin,
  });
  assert.equal(terminal.terminalDetail?.id, "t");
  assert.equal(terminal.tab, "history");
  const live = await resolveFocusedRecommendation({
    focusedId: "l", focusRequestId: "l", mergedActive: [rec("a")],
    fetchedHistory: null, fetchDetail: async () => rec("l"), originOf: origin,
  });
  assert.deepEqual(live.mergedActive.map((r) => r.id), ["a", "l"]);
  assert.equal(live.tab, "analysis");
  const stale = await resolveFocusedRecommendation({
    focusedId: "s", focusRequestId: "s", mergedActive: [rec("a")],
    fetchedHistory: null, fetchDetail: fail, originOf: origin,
  });
  assert.deepEqual(stale, { mergedActive: stale.mergedActive, terminalDetail: null, tab: null });
  assert.equal(stale.mergedActive.length, 1);
});

test("card flags flag unsupported intents and rich evidence", () => {
  const base = { evidence: [], knowledgeEvidence: [], rollupMemberIds: [], repositoryEvidence: [] };
  assert.deepEqual(cardFlags(base as never, "fix", 1), { unsupportedIntent: false, hasRichEvidence: false });
  assert.equal(cardFlags(base as never, null, 1).unsupportedIntent, true);
  assert.equal(cardFlags({ ...base, completionPacket: {} } as never, "fix", 2).unsupportedIntent, true);
  assert.equal(cardFlags({ ...base, completionPacket: {} } as never, "fix", 1).unsupportedIntent, false);
  assert.equal(cardFlags({ ...base, rollupMemberIds: ["x"] } as never, "fix", 1).hasRichEvidence, true);
  assert.equal(cardFlags({ ...base, repositoryEvidence: [{ path: "p" }] } as never, "fix", 1).hasRichEvidence, false);
  assert.equal(cardFlags({ ...base, repositoryEvidence: [{ excerpt: "e" }] } as never, "fix", 1).hasRichEvidence, true);
});

test("indexActiveRecommendationsByConcept indexes only active recommendations with canonical structured conceptIds", () => {
  const indexed = indexActiveRecommendationsByConcept([
    {
      id: "rec-1",
      title: "Add verify script",
      status: "proposed",
      brainAnalysis: { conceptIds: ["verification", "change-safety", "verification", "not-canonical"] },
    },
    {
      id: "rec-2",
      title: "Tighten branch checks",
      status: "executing",
      brainAnalysis: { conceptIds: ["change-safety"] },
    },
    {
      id: "rec-accepted",
      title: "Fix README Compose link",
      status: "accepted",
      brainAnalysis: { conceptIds: ["context-discovery"] },
    },
    {
      id: "rec-done",
      title: "Completed verification item",
      status: "completed",
      brainAnalysis: { conceptIds: ["verification"] },
    },
    {
      id: "rec-dismissed",
      title: "Dismissed observability item",
      status: "dismissed",
      brainAnalysis: { conceptIds: ["observability"] },
    },
    {
      id: "rec-obs",
      title: "Verification friction from Peon",
      status: "proposed",
    },
  ] as never);

  assert.deepEqual(indexed.get("verification"), [
    { id: "rec-1", title: "Add verify script", status: "proposed" },
  ]);
  assert.deepEqual(indexed.get("change-safety"), [
    { id: "rec-1", title: "Add verify script", status: "proposed" },
    { id: "rec-2", title: "Tighten branch checks", status: "executing" },
  ]);
  assert.deepEqual(indexed.get("context-discovery"), [
    { id: "rec-accepted", title: "Fix README Compose link", status: "accepted" },
  ]);
  assert.equal(indexed.has("observability"), false);
  assert.equal(indexed.has("not-canonical"), false);
});
