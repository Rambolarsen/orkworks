import test from "node:test";
import assert from "node:assert/strict";
import { startTrial, advanceTrial } from "../src/localTrial.ts";

test("each sample completion counts once, even with two report revisions", () => {
  let trial = startTrial();
  assert.equal(trial.completed, 0);
  for (let i = 1; i <= 6; i++) {
    trial = advanceTrial(trial, trial)!;
    assert.equal(trial.completed, i);
    if (i === 3) {
      assert.equal(trial.passed, 3, "the latest report supersedes the earlier failed check");
      assert.equal(trial.findings, 2, "the earlier independent findings still count");
    }
    assert.equal(trial.passed + trial.failed + trial.notRun + trial.missing, i);
  }
  assert.deepEqual(trial, {completed: 6, passed: 3, failed: 1, notRun: 1, missing: 1, reviewed: 3, findings: 2});
  assert.equal(advanceTrial(trial, trial), trial);
});

test("a stopped, repeated or superseded action cannot advance a new trial", () => {
  const first = startTrial();
  const next = advanceTrial(first, first)!;
  assert.equal(advanceTrial(next, first), next);
  assert.equal(advanceTrial(null, next), null);
  const fresh = startTrial();
  assert.equal(advanceTrial(fresh, first), fresh);
  assert.equal(fresh.completed, 0);
});
