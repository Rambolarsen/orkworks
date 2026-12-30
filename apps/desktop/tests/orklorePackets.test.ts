import assert from "node:assert/strict";
import test from "node:test";
import { completionPacket } from "./fixtures/completionPacket.ts";
import { examples, project } from "./fixtures/orklorePackets.ts";

test("only numeric labels and reported outcomes leave the invented packet", () => {
  const [first, second] = examples().before[2];
  assert.deepEqual(first, {revision: 1, snapshot: 1, result: "passed", review: "findings", usable: true});
  assert.deepEqual(second, {revision: 2, snapshot: 2, result: "passed", review: "no_findings", usable: true});
  assert.deepEqual(examples().after.at(-1), []);
  assert.doesNotMatch(JSON.stringify(examples()), /command|snapshot-|session|workspace|prompt|\.rs|2026/);
});

test("foreign, ambiguous, incomplete or stale evidence cannot contribute a pass", () => {
  const p = completionPacket;
  for (const change of [
    {schemaVersion: 2}, {evidenceVersion: 2},
    {sourceSessionId: "other", provenance: {...p.provenance, sourceSessionId: "other"}},
    {subject: {...p.subject, workspaceId: "other"}},
    {provenance: {...p.provenance, workspaceSnapshotId: "old"}},
    {provenance: {...p.provenance, sourceSessionId: "other"}},
    {subject: {...p.subject, attribution: "inconclusive" as const}},
    {verification: {...p.verification!, applicableRevision: "old"}},
    {missingEvidence: [{kind: "missing" as const, detail: "private"}]},
    {conflictingEvidence: [{kind: "conflict" as const, detail: "private"}]},
  ]) {
    assert.deepEqual(project([{...p, ...change}]), [
      {revision: 1, snapshot: 1, result: null, review: null, usable: false},
    ]);
  }
});

test("independent review must apply to the captured snapshot", () => {
  const p = completionPacket;
  const review = {reviewerSessionId: "reviewer", reviewerIdentity: "test", independent: true,
    outcome: "findings" as const, applicableRevision: p.subject.snapshotId, observedAt: p.observedAt};
  for (const change of [{independent: false}, {reviewerSessionId: p.sourceSessionId}, {applicableRevision: "old"}]) {
    const [row] = project([{...p, review: {...review, ...change}}]);
    assert.equal(row.review, null);
    assert.equal(row.result, "passed");
  }
  const rows = project([p, {...p, revision: 2, verification: null}]);
  assert.equal(rows[1].snapshot, rows[0].snapshot);
  assert.equal(rows[1].result, null);
});
