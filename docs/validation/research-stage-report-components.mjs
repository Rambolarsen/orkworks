// Decoded offline witnesses and supplied-fact checks for the selected stage branch.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {canonical, exact, hash, integer} from './root-bootstrap-components.mjs';
import {validateResearchPrefix} from './research-prefix-components.mjs';
import {measureCompletionRow, validateCompletionWidths} from './research-completion-components.mjs';
import {checkPostReportWidths} from './research-post-report-components.mjs';

const prefixRaw = readFileSync(new URL('research-prefix-components.json', import.meta.url));
const prefix = JSON.parse(prefixRaw);
const originalChild = prefix.views[2].rows.find(row => row.table === 'research_session_states').value.body.runtime;
const same = assert.deepEqual;
const fields = (record, keys) => Object.fromEntries(keys.split(' ').map(key => [key, record[key]]));
const digest = (domain, data) => hash(domain + '\n' + canonical(data));
const size = data => Buffer.byteLength(canonical(data));
const body = row => row.value.body;
const origin = sequence => ({
  storageEpoch: 'f'.repeat(64), commitSequence: String(sequence),
  changeDigest: hash('Unqualified stage report ' + sequence),
});
const ref = record => fields(body(record), 'workspaceId runId preparationRevision inputRevision inputDigest');
const decisionRef = record => ({key: record.key, digest: record.value.digest});
const update = (row, commit, changes) => ({
  ...row, value: {...row.value, lastCommit: commit, body: {...body(row), ...changes}},
});

export function checkContinue(request, current, facts) {
  assert.equal(facts.authority, 'Main', 'current Main authority');
  const run = body(current.run);
  assert.equal(run.state, 'paused', 'current paused run');
  assert.equal(run.stageContinueRequired, true, 'stage gate');
  same([request.run, request.expectedRunVersion, request.input],
    [current.run.key, run.runVersion, run.currentInput], 'current run and input');
  same(request.cancellation, body(current.selector).pendingStageContinue, 'historical cancellation');
  same([request.reviewContextId, request.sidecarGeneration],
    [facts.shownContext, run.parentRuntime?.sidecarGeneration], 'exact shown context');
  assert(facts.parentLive && run.parentRuntime, 'actual eligible parent');
  assert.equal(run.pendingClarification, null, 'unsupported clarification');
  return run.blockers.length ? 'blocked' : 'assessing';
}

export function checkReportCapture(capturedRun, currentRun) {
  same(capturedRun, currentRun, 'stale report capture');
}

function validateDecisionRecord(record) {
  assert(record?.table === 'research_lifecycle_records', 'original lifecycle record');
  const {key, request, readSet} = body(record);
  const commit = record.value.lastCommit;
  assert(['cancel-stage', 'continue-stage'].includes(request.kind), 'original lifecycle kind');
  const run = body(readSet.run);
  same(key, {kind: 'ui-decision', run: readSet.run.key, decisionId: request.decisionId}, 'original decision identity');
  const decisionDigest = digest('orkworks.research-lifecycle-decision.v1', body(record));
  same(record.value.digest, decisionDigest, 'original decision digest');
  same(record.key, key, 'original lifecycle key');
  same(record.value.receipt, {
    schemaVersion: 1, key, decisionDigest, runVersion: run.runVersion + 1,
    planVersion: request.kind === 'cancel-stage' ? body(readSet.currentPlan).planVersion + 1 : null,
    commit,
  }, 'original lifecycle receipt');
  validateCompletionWidths(record, size(fields(record, 'key value')));
}

export function retryStageDecision(record, request, facts) {
  assert.equal(facts.authority, 'Main', 'current Main lookup authority');
  validateDecisionRecord(record);
  same(request, body(record).request, 'original lifecycle request conflict');
  same(facts.originalCommit, record.value.lastCommit, 'original outcome');
  return structuredClone(record.value.receipt);
}

function validatePublication(publication, commit) {
  const {request, source, headRow, receiptRow} = publication;
  exact(request, 'schemaVersion operation stream expectedTaskVersion expectedRunVersion expectedReportHead report');
  assert.equal(request.schemaVersion, 1);
  assert.equal(request.expectedRunVersion, null);
  integer(request.expectedTaskVersion, 1, 2147483647);
  const {contentDigest, ...descriptor} = request.report;
  integer(descriptor.reportVersion, 1, 8);
  same(contentDigest, digest('orkworks.research-report.v1', descriptor), 'original report descriptor digest');
  const identity = prefix.chain.assignment.assignmentIdentity;
  const stream = fields(identity, 'workspaceId runId planId planRevision taskId reservationId childSessionId configurationDigest');
  same(request.stream, stream, 'original report stream');
  const identityKeys = 'runId planId planRevision taskId reservationId childSessionId configurationDigest sidecarGeneration launchGeneration';
  same(fields(descriptor, identityKeys), fields({...identity, ...originalChild}, identityKeys), 'original child runtime');
  const head = fields(request.report, 'reportId reportVersion contentDigest');
  assert.equal(request.operation, head.reportVersion === 1 ? 'submitResearchReport' : 'correctResearchReport');
  if (head.reportVersion === 1) {
    same(request.expectedReportHead, null, 'first report head');
  } else {
    same(fields(request.expectedReportHead, 'reportId reportVersion'),
      {reportId: head.reportId, reportVersion: head.reportVersion - 1}, 'prior report identity');
  }
  assert(size(request.report) <= 32768, 'report width');
  assert(size(request) <= 32768, 'normalized request width');
  same(source, {
    schemaVersion: 1, sourceKind: 'research-report',
    reportIdentity: {workspaceId: stream.workspaceId, ...fields(descriptor, identityKeys + ' reportId reportVersion')},
    sizeBytes: size(request.report), contentDigest,
  }, 'report evidence source');
  same(headRow, {table: 'report_heads', key: stream, value: {schemaVersion: 1, head, lastCommit: commit}}, 'original head');
  same(receiptRow, {
    table: 'report_receipts', key: {stream, reportVersion: head.reportVersion},
    value: {
      schemaVersion: 1, ...fields(request, 'operation expectedTaskVersion expectedRunVersion expectedReportHead'),
      requestDigest: digest('orkworks.research-report-request.v1', request),
      response: {schemaVersion: 1, acceptedHead: head}, lastCommit: commit,
    },
  }, 'original child receipt');
  checkPostReportWidths([headRow, receiptRow]);
}

export function retryStageReport(publication, request, facts) {
  assert(facts.authority === 'child' && facts.eligible
    && ['paused', 'blocked', 'assessing', 'researching'].includes(facts.runState), 'current child eligibility before lookup');
  assert(publication, 'original report required');
  same(request, publication.request, 'original report request conflict');
  same(facts.originalCommit, publication.receiptRow.value.lastCommit, 'original outcome');
  validatePublication(publication, facts.originalCommit);
  return structuredClone(publication.receiptRow.value.response);
}

function checkMainStep(step, before, sequence, label, cancellation) {
  exact(step, 'kind before record after measurement');
  const cancel = step.kind === 'cancel';
  const {record} = step;
  const run = body(before.run);
  const kind = cancel ? 'cancel-stage' : 'continue-stage';
  assert(record, 'original lifecycle record');
  same(step.before, before, 'lifecycle before snapshot');
  const request = body(record).request;
  exact(request, 'schemaVersion kind run expectedRunVersion input decisionId reviewContextId sidecarGeneration '
    + (cancel ? 'plan expectedPlanVersion reason' : 'cancellation'));
  same(fields(request, 'schemaVersion kind run expectedRunVersion input decisionId sidecarGeneration'), {
    schemaVersion: 1, kind, run: before.run.key, expectedRunVersion: run.runVersion, input: ref(before.input),
    decisionId: label + '-' + kind, sidecarGeneration: run.parentRuntime.sidecarGeneration,
  }, 'lifecycle current source request');
  same(request.reviewContextId, digest('offline stage shown context', [record.key, run.runVersion, run.currentInput]), 'fresh shown context');
  same(body(record).readSet, {
    expectedCommit: origin(sequence - 1), run: before.run, lifecycle: before.selector,
    pendingPlan: null, currentPlan: cancel ? before.plan : null,
  }, 'exact historical lifecycle snapshots');
  const commit = origin(sequence);
  same(record.value.lastCommit, commit, 'lifecycle commit binding');
  validateDecisionRecord(record);
  let changes;
  if (cancel) {
    same(request.plan, run.currentPlan, 'active approved plan');
    same(request.expectedPlanVersion, body(before.plan).planVersion, 'current plan version');
    assert.equal(request.reason, 'Cancel the approved research stage.');
    changes = {
      run: update(before.run, commit, {
        runVersion: run.runVersion + 1, state: 'paused', currentPlan: null,
        stageContinueRequired: true, pauseReason: 'stage_cancelled', resumeTarget: 'researching',
      }),
      plan: update(before.plan, commit, {status: 'cancelled', planVersion: request.expectedPlanVersion + 1}),
      selector: update(before.selector, commit, {pendingStageContinue: decisionRef(record)}),
      grant: 'revoked',
    };
  } else {
    same(request.cancellation, decisionRef(cancellation), 'historical cancellation');
    const target = checkContinue(request, before, {
      authority: 'Main', shownContext: request.reviewContextId, parentLive: true,
    });
    changes = {
      run: update(before.run, commit, {
        runVersion: run.runVersion + 1, state: target, stageContinueRequired: false, pauseReason: null, resumeTarget: null,
      }),
      selector: update(before.selector, commit, {pendingStageContinue: null}),
    };
  }
  same(step.after, {...before, ...changes}, cancel ? 'cancellation effects' : 'continuation effects');
  same(step.measurement, measureCompletionRow(record), 'lifecycle measurement');
}

function checkReportStep(step, before, sequence, label) {
  exact(step, 'kind before after publication');
  exact(step.publication, 'request source headRow receiptRow measurements');
  same(step.before, before, 'report before snapshot');
  const run = body(before.run);
  const task = body(before.task);
  const expectation = body(before.expectation);
  assert.equal(body(before.plan).status, 'cancelled');
  assert.equal(before.grant, 'revoked');
  same(body(before.launch).reservation, expectation.reservation, 'original retained reservation');
  same(body(before.collection).task, before.task.key, 'original collecting task');
  assert(expectation.collecting && body(before.collection).active);
  assert.equal(body(before.bridge).state, 'nonterminal');
  const {request, source, headRow, receiptRow, measurements} = step.publication;
  same([request.expectedTaskVersion, request.expectedReportHead],
    [task.taskVersion, before.head], 'report request uses the current task and exact prior head');
  assert.notEqual(task.taskVersion, body(before.bridge).assignmentIdentity.taskVersion);
  const commit = origin(sequence);
  validatePublication(step.publication, commit);
  const {contentDigest, ...descriptor} = request.report;
  const {contentDigest: originalDigest, ...original} = prefix.reportAssumption.report;
  same(descriptor, {
    ...original, reportVersion: before.head ? 2 : 1,
    uncertainties: ['Synthetic stage-cancellation report — ' + label + '.'],
  }, 'descriptor preserves the original report role');
  const {inputDigest: oldDigest, ...previousInput} = body(before.input);
  const records = previousInput.records.filter(record => record.kind !== 'research-report');
  same(previousInput.records.filter(record => record.kind === 'research-report'),
    before.head ? [{kind: 'research-report', source: expectation.selectedReport}] : [], 'retained selected stream');
  records.push({kind: 'research-report', source});
  records.sort((a, b) => Buffer.compare(Buffer.from(a.kind), Buffer.from(b.kind))
    || Buffer.compare(Buffer.from(canonical(a)), Buffer.from(canonical(b))));
  const revision = previousInput.inputRevision + 1;
  const input = {...previousInput, preparationRevision: revision, inputRevision: revision, records};
  input.inputDigest = digest('orkworks.preparation-input.v1', input);
  const inputRow = {
    table: before.input.table, key: fields(input, 'workspaceId runId preparationRevision inputRevision'),
    value: {schemaVersion: 1, body: input, producer: prefix.inputs[1].value.producer, lastCommit: commit},
  };
  const after = {
    ...before, input: inputRow, head: headRow.value.head,
    run: update(before.run, commit, {runVersion: run.runVersion + 1, currentInput: ref(inputRow)}),
    collection: update(before.collection, commit, {collectionVersion: body(before.collection).collectionVersion + 1}),
    expectation: update(before.expectation, commit, {
      selectedReport: source, expectationVersion: expectation.expectationVersion + 1,
    }),
  };
  same(step.after, after, 'report effects preserve assessment, stage, cancelled plan, and child');
  same(measurements, checkPostReportWidths([headRow, receiptRow, after.input, after.run,
    after.collection, after.expectation]), 'report measurements');
}

export function validateStageReports(packet) {
  exact(packet, 'prefixSha256 originalAssessment cases');
  same(packet.prefixSha256, hash(prefixRaw), 'retained prefix bytes');
  validateResearchPrefix(prefix);
  same(packet.originalAssessment, prefix.inputs[0], 'retained parent assessment origin');
  assert.equal(packet.cases.length, 4);
  for (const [i, label] of ['first-before', 'correction-before', 'first-after', 'correction-after'].entries()) {
    exact(packet.cases[i], 'id cancel steps');
    const {id, cancel, steps} = packet.cases[i];
    same(id, label);
    same(cancel.kind, 'cancel');
    same(steps.map(step => step.kind), i < 2 ? ['report', 'continue'] : ['continue', 'report']);
    const offset = i % 2;
    const inputs = prefix.views[2 + offset].rows;
    const find = table => inputs.find(row => row.table === table);
    const run = find('research_run_controls');
    const base = 80 + 10 * i;
    const before = {
      run: offset ? update(run, origin(base - 2), {
        state: 'blocked', blockers: [{
          id: 'capacity-held', kind: 'capacity-exceeded', task: null, detail: 'Retain the independent capacity blocker.',
        }],
      }) : run,
      plan: find('research_plan_controls'), task: find('research_task_controls'),
      bridge: find('research_session_states'), launch: find('research_launch_controls'),
      collection: find('research_collections'), expectation: find('research_expectations'),
      input: prefix.inputs[offset], head: offset ? prefix.reportAssumption.head : null, grant: 'active',
      selector: {
        table: 'research_lifecycle_state', key: run.key, value: {
          schemaVersion: 1, lastCommit: origin(base - 2), body: {
            schemaVersion: 1, run: run.key, summaryVersion: 0, completedResearchPlan: null, currentSummary: null,
            pendingStageContinue: null, finishDisposition: null,
          },
        },
      },
    };
    checkMainStep(cancel, before, base, label, null);
    let current = cancel.after;
    for (const [index, step] of steps.entries()) {
      const sequence = base + index + 1;
      if (step.kind === 'report') checkReportStep(step, current, sequence, label);
      else checkMainStep(step, current, sequence, label, cancel.record);
      current = step.after;
    }
  }
}
