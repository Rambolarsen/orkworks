import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { unverifiedRecommendation } from "./fixtures/unverifiedAdvice.ts";

const require = createRequire(import.meta.url);
const compiled = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/RecommendationOutcome.tsx", import.meta.url))],
  bundle: true, write: false, platform: "node", format: "cjs", packages: "external",
});
const module = { exports: {} };
new Function("require", "module", "exports", compiled.outputFiles[0].text)(require, module, module.exports);
const { RecommendationOutcomeSummary: Summary, RecommendationOutcomeDetails: Details } = module.exports;
const legacy = { ...unverifiedRecommendation(), workspaceId: "/repo", status: "completed", targetSessionId: "handled-session", updatedAt: "2026-12-03T09:00:00Z" };
const packet = {
  schemaVersion: 1, evidenceVersion: 1, packetId: "fixture", sourceSessionId: "source-session",
  provenance: { workspaceId: "/repo", sourceSessionId: "source-session", workspaceSnapshotId: "snapshot" },
  subject: { workspaceId: "/repo", snapshotId: "snapshot", attribution: "unambiguous" },
  verification: { result: "passed", applicableRevision: "snapshot", command: "pnpm test", observedAt: "2026-12-02T09:00:00Z" },
  review: { independent: true, reviewerSessionId: "reviewer-session", reviewerIdentity: "Fixture reviewer", outcome: "no_findings", applicableRevision: "snapshot", observedAt: "2026-12-02T09:01:00Z" },
  revision: 1, evidenceFingerprint: "a".repeat(64), missingEvidence: [], conflictingEvidence: [],
  approval: {revision: 1, evidenceFingerprint: "a".repeat(64), idempotencyKey: "fixture-key"}, completionIdempotencyKey: "fixture-key",
};
const backed = { ...legacy, assessment: undefined, verificationStatus: undefined, completionPacket: packet, sourceSessionIds: [packet.sourceSessionId] };
const render = (component, recommendation, knownSessionIds = new Set(["handled-session"])) =>
  renderToStaticMarkup(createElement(component, { recommendation, knownSessionIds, onSelectSession: () => {} }));

test("legacy complete records expose handling identity and unknown verification/effectiveness", () => {
  assert.match(render(Summary, legacy), /Completion recorded.*Verification unknown.*Effectiveness unknown/);
  const html = render(Details, legacy);
  assert.match(html, /Completion record update<\/dt><dd>2026-12-03T09:00:00Z/);
  assert.match(html, /Completion verification<\/dt><dd>Unknown/);
  assert.match(html, /Advice verification<\/dt><dd>Unverified/);
  assert.match(html, /No completion packet retained/);
  assert.match(html, /Open handling session handled-session/);
  assert.match(html, /Activity checkpoints if retained/);
  const missing = render(Details, legacy, new Set());
  assert.match(missing, /Handling session handled-session unavailable/);
  assert.doesNotMatch(missing, /<button/);
});

test("packet evidence reports a passed check and independent review only for its exact captured snapshot", () => {
  const html = render(Details, backed);
  assert.match(html, /Passed for the captured snapshot/);
  assert.match(html, /No findings for the captured snapshot/);
  assert.match(html, /Recorded check command<\/dt><dd>pnpm test/);
  assert.match(html, /Completion verification<\/dt><dd>Unknown/);
  assert.match(html, /Effectiveness<\/dt><dd>Unknown/);
  assert.match(html, /not verification of later completed work/);
  for (const altered of [
    {...packet, subject: {...packet.subject, workspaceId: "/other"}},
    {...packet, provenance: {...packet.provenance, sourceSessionId: "different"}},
    {...packet, subject: {...packet.subject, attribution: "inconclusive"}},
    {...packet, missingEvidence: [{kind: "missing"}]},
    {...packet, conflictingEvidence: [{kind: "conflict"}]},
    {...packet, missingEvidence: {invalid: true}},
    {...packet, schemaVersion: 99},
  ]) {
    const actual = render(Details, {...backed, completionPacket: altered});
    assert.match(actual, /Recorded snapshot check<\/dt><dd>Applicability unknown/);
    assert.doesNotMatch(actual, /Passed for the captured snapshot|No findings for the captured snapshot/);
  }
  const stale = render(Details, {...backed, completionPacket: {...packet, verification: {...packet.verification, applicableRevision: "old"}}});
  assert.match(stale, /Recorded snapshot check<\/dt><dd>Applicability unknown/);
});

test("failed, not run, missing and non-independent checks and reviews stay distinct", () => {
  for (const [result, label] of [["failed", "Failed"], ["not_run", "Not run"]]) {
    const actual = render(Details, {...backed, completionPacket: {...packet, verification: {...packet.verification, result}, review: null}});
    assert.match(actual, new RegExp(label + " for the captured snapshot"));
    assert.match(actual, /Independent review<\/dt><dd>Not recorded/);
    assert.doesNotMatch(actual, /Passed for the captured snapshot/);
  }
  const absent = render(Details, {...backed, completionPacket: {...packet, verification: null, review: {...packet.review, reviewerSessionId: packet.sourceSessionId}}});
  assert.match(absent, /Recorded snapshot check<\/dt><dd>Not recorded/);
  assert.match(absent, /Independent review<\/dt><dd>Applicability unknown/);
});

test("redacted or invalid-time completed records do not claim retained-check verification", () => {
  const actual = render(Details, {...backed, updatedAt: "2026-12-03", assessment: {accessRedacted: true}});
  assert.match(actual, /Completion record update<\/dt><dd>Unknown/);
  assert.match(actual, /Evidence access changed/);
  assert.doesNotMatch(actual, /Passed for the captured snapshot|No findings for the captured snapshot|Activity checkpoints|pnpm test|Fixture reviewer/);
});

test("cleanup completion does not invent audit results, and other statuses have no completion outcome", () => {
  const cleanup = {...legacy, type: "cleanup", audit: {entries: [{id: "flagged"}]}};
  const actual = render(Details, cleanup);
  assert.match(actual, /Cleanup outcome<\/dt><dd>Recorded complete/);
  assert.match(actual, /flagged proposals, not applied dismissals/);
  assert.match(actual, /Per-entry outcomes unknown/);
  assert.doesNotMatch(actual, /<button|Open handling session/);
  assert.match(render(Details, {...cleanup, audit: null}), /Audit details unavailable/);
  for (const status of ["proposed", "accepted", "executing", "dismissed", "superseded", "expired", "failed", "rolled_up"]) {
    assert.equal(render(Summary, {...legacy, status}), "");
    assert.equal(render(Details, {...legacy, status}), "");
  }
});

test("scope-mismatched or incomplete completion packets cannot claim applicable evidence", () => {
  for (const recommendation of [
    {...backed, sourceSessionIds: []},
    {...backed, sourceSessionIds: ["different"]},
    {...backed, sourceSessionIds: [packet.sourceSessionId, "other"]},
    {...backed, assessment: legacy.assessment, verificationStatus: legacy.verificationStatus},
    {...backed, completionPacket: {...packet, approval: null}},
    {...backed, completionPacket: {...packet, completionIdempotencyKey: "wrong"}},
    {...backed, completionPacket: {...packet, subject: {...packet.subject, workspaceId: "/other", snapshotId: "foreign"}}},
  ]) {
    const actual = render(Details, recommendation);
    assert.match(actual, /Recorded snapshot check<\/dt><dd>Applicability unknown/);
    assert.match(actual, /Packet snapshot<\/dt><dd>Unknown/);
    assert.doesNotMatch(actual, /Passed for the captured snapshot|No findings for the captured snapshot|pnpm test|foreign/);
  }
});
