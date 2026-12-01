import { pythonCommand } from './python-command.mjs';
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {spawnSync} from 'node:child_process';
import {test} from 'node:test';
import {canonical, hash} from './root-bootstrap-components.mjs';
import {checkPostReportWidths} from './research-post-report-components.mjs';

const raw = () => readFileSync(new URL('research-stage-report-components.json', import.meta.url));
const packet = () => JSON.parse(raw());
const module = () => import('./research-stage-report-components.mjs');

test('four stage orderings preserve original authority, assessment, and live task CAS', async () => {
  const {validateStageReports} = await module();
  const p = packet();
  const saved = structuredClone(p);
  validateStageReports(p);
  assert.deepEqual(p, saved);
  assert.deepEqual(p.cases.map(c => c.steps.map(s => s.kind)), [
    ['report', 'continue'], ['report', 'continue'], ['continue', 'report'], ['continue', 'report'],
  ]);
  assert.deepEqual(p.cases.map(c => c.cancel.record.value.receipt.runVersion), [11, 12, 11, 12]);
  for (const [i, c] of p.cases.entries()) {
    const report = c.steps.find(s => s.kind === 'report');
    const continuation = c.steps.find(s => s.kind === 'continue');
    assert.equal(report.publication.request.expectedTaskVersion, 7);
    assert.equal(report.before.bridge.value.body.assignmentIdentity.taskVersion, 2);
    assert.equal(report.before.run.value.body.stageContinueRequired, i < 2);
    assert.equal(report.after.run.value.body.stageContinueRequired, i < 2);
    assert.equal(report.after.input.value.body.inputRevision, i % 2 ? 4 : 3);
    assert.equal(report.after.input.value.body.decision.inputRevision, 2);
    assert.equal(report.after.input.value.producer.kind, 'child');
    assert.equal(continuation.after.run.value.body.state, i % 2 ? 'blocked' : 'assessing');
    assert.equal(continuation.record.value.receipt.planVersion, null);
    assert.equal(continuation.after.plan.value.body.planVersion, 3);
    assert.deepEqual(report.before.selector, report.after.selector);
    assert.deepEqual(report.before.plan, report.after.plan);
    assert.deepEqual(report.before.bridge, report.after.bridge);
    assert.notDeepEqual(report.after.input.value.body.inputDigest, report.before.input.value.body.inputDigest);
  }
});

test('Python regenerates the retained UTF-8 LF bytes', () => {
  const dir = mkdtempSync(join(tmpdir(), 'stage report '));
  try {
    const out = join(dir, 'report.json');
    const tool = fileURLToPath(new URL('generate-research-stage-report.py', import.meta.url));
    const result = spawnSync(pythonCommand, [tool, '--output', out], {encoding: 'utf8'});
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(readFileSync(out), raw());
  } finally {
    rmSync(dir, {recursive: true, force: true});
  }
});

for (const [name, mutate, message] of [
  ['missing cancellation', c => c.cancel.record = null, /lifecycle record/],
  ['replacement reservation', c => c.cancel.after.launch.value.body.reservation.reservationId = 'other', /cancellation effects/],
  ['stale task CAS', c => c.steps[0].publication.request.expectedTaskVersion = 2, /report request/],
  ['rewritten assessment', c => c.steps[0].after.input.value.body.decision.inputRevision++, /report effects/],
  ['rewritten selector origin', c => c.steps[0].after.selector.value.lastCommit = c.steps[0].after.run.value.lastCommit, /report effects/],
  ['wrong input producer', c => c.steps[0].after.input.value.producer.kind = 'parent', /report effects/],
  ['run version advanced twice', c => c.steps[0].after.run.value.body.runVersion++, /report effects/],
  ['cancelled grant restored', c => c.steps[0].after.grant = 'active', /report effects/],
  ['shortened partial charge', c => c.steps[0].publication.measurements[0].wrapperBytes--, /report measurements/],
  ['reused cancellation context', c => c.steps[1].record.value.body.request.reviewContextId = c.cancel.record.value.body.request.reviewContextId, /shown context/],
  ['wrong historical cancellation', c => {
    const {value} = c.steps[1].record;
    value.body.request.cancellation.digest = '0'.repeat(64);
    value.digest = value.receipt.decisionDigest = hash('orkworks.research-lifecycle-decision.v1\n' + canonical(value.body));
  }, /historical cancellation/],
]) {
  test('denies ' + name, async () => {
    const {validateStageReports} = await module();
    const p = packet();
    mutate(p.cases[0]);
    assert.throws(() => validateStageReports(p), message);
  });
}

test('admission rejects both stale race captures and unsupported continuation', async () => {
  const {checkContinue, checkReportCapture} = await module();
  const [before, , after] = packet().cases;
  const [report, continuation] = before.steps;
  const current = {authority: 'Main', shownContext: continuation.record.value.body.request.reviewContextId, parentLive: true};
  assert.equal(checkContinue(continuation.record.value.body.request, report.after, current), 'assessing');
  const staleMain = {...continuation.record.value.body.request,
    expectedRunVersion: report.before.run.value.body.runVersion, input: report.before.run.value.body.currentInput};
  assert.throws(() => checkContinue(staleMain, report.after, current), /current run and input/);
  assert.throws(() => checkContinue(continuation.record.value.body.request, report.after, {...current, parentLive: false}), /eligible parent/);
  const clarifying = structuredClone(report.after);
  clarifying.run.value.body.pendingClarification = {unanswered: true};
  assert.throws(() => checkContinue(continuation.record.value.body.request, clarifying, current), /unsupported clarification/);
  assert.throws(() => checkReportCapture(after.cancel.after.run, after.steps[0].after.run), /stale report capture/);
});

test('original results survive current versions while revoked or missing outcomes deny', async () => {
  const {retryStageDecision, retryStageReport} = await module();
  const c = packet().cases[2];
  const [continuation, report] = c.steps;
  for (const step of [c.cancel, continuation]) {
    const record = step.record;
    const result = retryStageDecision(record, record.value.body.request, {
      authority: 'Main', originalCommit: record.value.lastCommit, runVersion: 999,
    });
    assert.deepEqual(result, record.value.receipt);
    assert.throws(() => retryStageDecision(record, record.value.body.request, {authority: 'Main'}), /original outcome/);
  }
  const publication = report.publication;
  const facts = {authority: 'child', eligible: true, runState: 'assessing', originalCommit: publication.receiptRow.value.lastCommit, runVersion: 999, inputRevision: 64};
  assert.deepEqual(retryStageReport(publication, publication.request, facts), publication.receiptRow.value.response);
  assert.throws(() => retryStageReport(null, null, {...facts, runState: 'cancelled'}), /child eligibility/);
  assert.throws(() => retryStageReport(publication, publication.request, {...facts, originalCommit: null}), /original outcome/);
  assert.throws(() => retryStageReport(publication, {...publication.request, expectedTaskVersion: 2}, facts), /original report request/);
});

test('literal represented report charges and widths match each alternative', () => {
  const totals = packet().cases.map(c => {
    const rows = c.steps.find(s => s.kind === 'report').publication.measurements;
    return ['chargeBytes', 'wrapperBytes'].map(key => rows.reduce((sum, row) => sum + row[key], 0));
  });
  assert.deepEqual(totals, [[9341, 10547], [9580, 10786], [9323, 10535], [9560, 10772]]);
});

test('input version and record count caps reject one beyond each bound', () => {
  const input = packet().cases[0].steps[0].after.input;
  input.value.body.inputRevision = input.value.body.preparationRevision = 64;
  checkPostReportWidths([input]);
  input.value.body.inputRevision = input.value.body.preparationRevision = 65;
  assert.throws(() => checkPostReportWidths([input]));
  input.value.body.inputRevision = input.value.body.preparationRevision = 64;
  input.value.body.records = Array(257).fill({kind: 'padding'});
  assert.throws(() => checkPostReportWidths([input]), /input record count/);
});

test('a rehashed oversized descriptor still denies an exact retry', async () => {
  const {retryStageReport} = await module();
  const publication = packet().cases[0].steps[0].publication;
  const report = publication.request.report;
  report.uncertainties = ['x'.repeat(32768)];
  delete report.contentDigest;
  report.contentDigest = hash('orkworks.research-report.v1\n' + canonical(report));
  assert.throws(() => retryStageReport(publication, publication.request, {
    authority: 'child', eligible: true, runState: 'paused',
    originalCommit: publication.receiptRow.value.lastCommit,
  }), /report width/);
});
