import { pythonCommand } from './python-command.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {canonical, hash} from './root-bootstrap-components.mjs';
import {
  validateResearchExecutionLaunch,
  validateExecutionLaunchWidths,
  measureExecutionLaunchRow,
  checkExecutionReservation,
  checkExecutionAllocation,
  checkExecutionInterruptionPrecedence,
  checkExecutionOrdinaryEnd,
  checkExecutionResumeClassification,
} from './research-execution-launch-components.mjs';

const generate = () =>
  execFileSync(pythonCommand, [fileURLToPath(new URL('generate-research-execution-launch.py', import.meta.url))]);
const raw = readFileSync(new URL('research-execution-launch-components.json', import.meta.url));
const packet = () => JSON.parse(raw);

test('independent Python regeneration matches retained UTF-8/LF JSON oracle byte-for-byte', () => {
  assert.deepEqual(generate(), raw);
  const p = packet();
  const before = canonical(p);
  assert.deepEqual(validateResearchExecutionLaunch(p), p.measurements);
  assert.equal(canonical(p), before, 'validator must not mutate input');
});

test('missing packaging is rejected', () => {
  assert.throws(() => validateResearchExecutionLaunch({}));
});

for (const [name, mutate] of [
  [
    'approval fails to set positive executing state',
    p => {
      p.approvalExecuting.runAfter.value.body.state = 'awaiting_execution_approval';
    },
  ],
  [
    'reapproval keeps stale resumeTarget',
    p => {
      p.approvalExecuting.reapproval.runAfter.value.body.resumeTarget = 'executing';
    },
  ],
  [
    'execution reservation fabricates a ResearchScopeRef field',
    p => {
      p.phase1Reservation.reservationRow.value.body.scope = {scopeId: 'fake'};
    },
  ],
  [
    'execution reservation digest drifts',
    p => {
      p.phase1Reservation.reservationRow.value.body.reservationDigest = hash('drifted');
    },
  ],
  [
    'execution reservation violates zero-collection rule',
    p => {
      p.phase1Reservation.collectionEffect.expectationsCreated = 1;
    },
  ],
  [
    'execution reservation issues ResearchReportCapability',
    p => {
      p.phase1Reservation.collectionEffect.researchReportCapabilityIssued = true;
    },
  ],
  [
    'allocation reuses research worktree group',
    p => {
      p.phase2Allocation.outcome.allocationRow.value.body.group.groupId = 'prefix-research';
    },
  ],
  [
    'observedDirectories not UTF-8 sorted by kind',
    p => {
      p.phase2Allocation.outcome.launchAfter.value.body.observedDirectories.reverse();
    },
  ],
  [
    'frozen P.taskVersion recaptures live taskVersion 4',
    p => {
      p.phase3AttachmentPreparation.assignmentIdentity.taskVersion = 4;
    },
  ],
  [
    'execution assignment source fabricates a ResearchScopeRef',
    p => {
      p.phase3AttachmentPreparation.assignmentObjectRow.value.body.scope = {scopeId: 'fake'};
    },
  ],
  [
    'producerSource uses flat 3-key object instead of nested ObjectRef',
    p => {
      const i = p.phase3AttachmentPreparation.authorizationRow.value.body.intent;
      i.producerSource = {
        kind: 'research-execution-assignment-source',
        key: i.assignmentIdentity,
        digest: i.producerSource.digest,
      };
    },
  ],
  [
    'preparation authorization uses research-only authority.kind',
    p => {
      p.phase3AttachmentPreparation.authorizationRow.value.body.intent.authority.kind =
        'original-parent-research-source';
    },
  ],
  [
    'ordinary dispatch uses research-source-attach instead of research-execution-source-attach',
    p => {
      p.phase3AttachmentPreparation.dispatch.commandKind = 'research-source-attach';
    },
  ],
  [
    'ordinary member assignmentSourceDigest drifts from execution assignment digest',
    p => {
      p.phase3AttachmentPreparation.ordinaryMember.assignmentSourceDigest = hash('wrong');
    },
  ],
  [
    'assignment zero ledger carries nonzero used charge',
    p => {
      p.phase3AttachmentPreparation.assignmentZeroLedgers[0].used = '1';
    },
  ],
  [
    'spawn intent inserts runtime attachment prematurely',
    p => {
      p.phase4SpawnRunning.intent.runtimeAttachmentInserted = true;
    },
  ],
  [
    'execution child startup includes ORKWORKS RETAINED RESEARCH INPUT v1',
    p => {
      p.phase4SpawnRunning.outcome.startupDelivery.retainedResearchInputIncluded = true;
    },
  ],
  [
    'ordinary UI resume overwrites frozen original spawnRuntime',
    p => {
      p.ordinaryLifecycle.uiResume.launchAfter.value.body.spawnRuntime.launchGeneration = '1'.repeat(64);
    },
  ],
  [
    'ordinary child end releases capacity while launch.phase is interrupted',
    p => {
      p.ordinaryLifecycle.interruptedEnd.capacityReleased = true;
    },
  ],
  [
    'interruption reopens absorbing cancelled run to blocked',
    p => {
      p.interruptionsAndPrecedence.spawnUnknownWhileCancelled.runAfter.value.body.state = 'blocked';
    },
  ],
  [
    'interruption clobbers concurrent paused run to blocked',
    p => {
      p.interruptionsAndPrecedence.spawnUnknownWhilePaused.runAfter.value.body.state = 'blocked';
    },
  ],
  [
    'research_preparation_authorizations misassigned to child-control-retained-bytes',
    p => {
      p.catalogAlignment.poolAttribution.childSourceRetainedBytes =
        p.catalogAlignment.poolAttribution.childSourceRetainedBytes.filter(
          f => f !== 'research_preparation_authorizations',
        );
      p.catalogAlignment.poolAttribution.childControlRetainedBytes.push('research_preparation_authorizations');
    },
  ],
]) {
  test(`mutation rejected: ${name}`, () => {
    const p = packet();
    mutate(p);
    assert.throws(() => validateResearchExecutionLaunch(p));
  });
}

for (const [field, mutate] of [
  ['assignment identity', body => { body.assignmentIdentity.taskVersion = 9; }],
  ['plan', body => { body.plan.planDefinitionDigest = '0'.repeat(64); }],
  ['configuration', body => { body.configuration.configurationDigest = '0'.repeat(64); }],
  ['research binding', body => { body.researchBinding.summary.summaryDigest = '0'.repeat(64); }],
  ['approval', body => { body.approval.approvalDigest = '0'.repeat(64); }],
  ['reservation', body => { body.reservation.reservationDigest = '0'.repeat(64); }],
  ['allocation', body => { body.allocation.allocationDigest = '0'.repeat(64); }],
  ['attachment', body => { body.attachmentId = 'execution-attachment-9'; }],
  ['criteria', body => { body.criteria[0].requirement = 'optional'; }],
  ['rubric', body => { body.rubric.version = 9; }],
]) {
  test(`assignment source rejects a rehashed ${field} drift`, () => {
    const p = packet();
    const {assignmentObjectRow, authorizationRow, ordinaryMember, ordinaryLineage} = p.phase3AttachmentPreparation;
    mutate(assignmentObjectRow.value.body);
    const assignmentDigest = hash('orkworks.research-execution-assignment-source.v1\n' + canonical(assignmentObjectRow.value.body));
    assignmentObjectRow.value.digest = assignmentDigest;
    ordinaryMember.assignmentSourceDigest = ordinaryLineage.linkage.assignmentSourceDigest = assignmentDigest;
    authorizationRow.value.body.intent.producerSource.digest = assignmentDigest;
    authorizationRow.value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(authorizationRow.value.body));
    assert.throws(() => validateResearchExecutionLaunch(p), /assignment source retained records/);
  });
}

for (const [field, mutate] of [
  ['attachment', intent => { intent.attachment.attachmentDigest = '0'.repeat(64); }],
  ['assignment', intent => { intent.assignmentIdentity.taskVersion = 9; }],
  ['controls', intent => { intent.controls.run.value.body.runVersion = 59; }],
]) {
  test(`preparation authorization rejects rehashed ${field} drift`, () => {
    const p = packet();
    const {value} = p.phase3AttachmentPreparation.authorizationRow;
    mutate(value.body.intent);
    value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(value.body));
    assert.throws(() => validateResearchExecutionLaunch(p), /preparation intent retained/);
  });
}

for (const [phase, select] of [
  ['spawn', p => p.phase4SpawnRunning.outcome],
  ['resume', p => p.ordinaryLifecycle.uiResume],
]) {
  for (const [field, mutate] of [
    ['assignment', row => { row.value.body.assignmentIdentity.taskVersion = 9; }],
    ['attachment', row => { row.value.body.attachmentId = 'execution-attachment-9'; }],
    ['key', row => { row.key.sessionId = 'execution-child-9'; }],
  ]) {
    test(`${phase} runtime rejects rehashed prepared-child ${field} drift`, () => {
      const p = packet();
      const {runtimeRow, sessionAfter} = select(p);
      const recorded = p.measurements.find(({table, key}) =>
        table === runtimeRow.table && canonical(key) === canonical(runtimeRow.key));
      assert(recorded);
      mutate(runtimeRow);
      recorded.key = runtimeRow.key;
      runtimeRow.value.digest = hash('orkworks.research-source-runtime-attachment.v1\n' + canonical(runtimeRow.value.body));
      sessionAfter.value.body.runtime = {...runtimeRow.key, attachmentDigest: runtimeRow.value.digest};
      assert.throws(() => validateResearchExecutionLaunch(p), /runtime (body|key) prepared child/);
    });
  }
}

test('ordinary preparation rejects jointly changed frozen assignment identities', () => {
  const p = packet();
  const {ordinaryMember, ordinaryLineage} = p.phase3AttachmentPreparation;
  ordinaryMember.assignmentIdentity.taskVersion = ordinaryLineage.linkage.assignmentIdentity.taskVersion = 9;
  assert.throws(() => validateResearchExecutionLaunch(p), /ordinary member frozen assignment/);
});

test('ordinary preparation rejects jointly changed attachment identities', () => {
  const p = packet();
  const {ordinaryMember, ordinaryLineage} = p.phase3AttachmentPreparation;
  ordinaryMember.attachmentId = ordinaryLineage.linkage.attachmentId = 'execution-attachment-9';
  assert.throws(() => validateResearchExecutionLaunch(p), /ordinary member attachment/);
});

for (const field of ['sidecarGeneration', 'launchGeneration']) {
  test(`initial runtime rejects a jointly changed reserved ${field}`, () => {
    const p = packet();
    const {intent, outcome} = p.phase4SpawnRunning;
    for (const phase of [intent, outcome, p.ordinaryLifecycle.uiResume]) {
      phase.launchAfter.value.body.spawnRuntime[field] = '0'.repeat(64);
    }
    assert.throws(() => validateResearchExecutionLaunch(p), /initial runtime key and reserved spawn/);
  });

  test(`initial runtime rejects a rehashed attachment body with the wrong ${field}`, () => {
    const p = packet();
    const {runtimeRow, sessionAfter} = p.phase4SpawnRunning.outcome;
    runtimeRow.value.body[field] = '0'.repeat(64);
    runtimeRow.value.digest = hash('orkworks.research-source-runtime-attachment.v1\n' + canonical(runtimeRow.value.body));
    sessionAfter.value.body.runtime.attachmentDigest = runtimeRow.value.digest;
    assert.throws(() => validateResearchExecutionLaunch(p), /initial runtime body and reserved spawn/);
  });
}

for (const [phase, select] of [
  ['spawn outcome', p => p.phase4SpawnRunning.outcome],
  ['UI resume', p => p.ordinaryLifecycle.uiResume],
]) {
  for (const field of ['attachmentDigest', 'launchGeneration']) {
    test(`${phase} rejects a session reference with the wrong ${field}`, () => {
      const p = packet();
      const {sessionAfter} = select(p);
      sessionAfter.value.body.runtime[field] = '0'.repeat(64);
      assert.throws(() => validateResearchExecutionLaunch(p), /session runtime attachment/);
    });
  }
}

const sessionSnapshots = [
  ['prepared', p => p.phase3AttachmentPreparation.sessionAfter],
  ['spawned', p => p.phase4SpawnRunning.outcome.sessionAfter],
  ['ended', p => p.ordinaryLifecycle.normalEnd.sessionAfter],
  ['resumed', p => p.ordinaryLifecycle.uiResume.sessionAfter],
];
for (const [index, [phase, select]] of sessionSnapshots.entries()) {
  for (const [field, mutate] of [
    ['assignment', row => { row.value.body.assignmentIdentity.taskVersion = 9; }],
    ['attachment', row => { row.value.body.attachmentId = 'execution-attachment-9'; }],
    ['session ID', row => { row.value.body.sessionId = 'execution-child-9'; }],
    ['reservation', row => { row.value.body.reservation.reservationDigest = '0'.repeat(64); }],
    ['task', row => { row.value.body.task.taskId = 'different-task'; }],
    ['row key', row => { row.key.taskId = 'different-task'; }],
  ]) {
    test(`${phase} session rejects a mismatched prepared-child ${field}`, () => {
      const p = packet();
      const session = select(p);
      mutate(session);
      const recorded = p.measurements.filter(row => row.table === 'research_session_states')[index];
      recorded.key = session.key;
      assert.throws(() => validateResearchExecutionLaunch(p), /session (key|body) prepared child/);
    });
  }
}

for (const [field, mutate] of [
  ['task', req => { req.task.taskId = 'different-task'; }],
  ['configuration', req => { req.configuration.configurationDigest = '0'.repeat(64); }],
  ['run version', req => { req.expectedRunVersion++; }],
  ['task version', req => { req.expectedTaskVersion++; }],
]) {
  test(`new reservation rejects a mismatched input ${field}`, () => {
    const p = packet();
    mutate(p.phase1Reservation.logicalInput);
    assert.throws(() => validateResearchExecutionLaunch(p), /reservation input retained approval/);
  });

  if (field !== 'run version') {
    test(`reservation retry rejects a mismatched input ${field}`, () => {
      const p = packet();
      mutate(p.phase1Reservation.idempotentRetry.submittedInput);
      assert.throws(() => validateResearchExecutionLaunch(p), /retry conflict/);
    });
  }
}

test('reservation retry checks frozen coordinates before live run-version CAS', () => {
  const p = packet();
  p.phase1Reservation.idempotentRetry.submittedInput.expectedRunVersion++;
  assert.doesNotThrow(() => validateResearchExecutionLaunch(p));
});

for (const [name, mutate] of [
  ['running attachment', p => { p.phase4SpawnRunning.outcome.launchAfter.value.body.attachmentId = 'execution-attachment-9'; }],
  ['running task reservation', p => { p.phase4SpawnRunning.outcome.taskAfter.value.body.reservation.reservationDigest = '0'.repeat(64); }],
  ['resumed allocation', p => { p.ordinaryLifecycle.uiResume.launchAfter.value.body.allocation.allocationDigest = '0'.repeat(64); }],
  ['interrupted launch task', p => { p.interruptionsAndPrecedence.spawnUnknownWhilePaused.launchAfter.value.body.task.taskId = 'different-task'; }],
]) {
  test(`launch chain rejects mismatched ${name}`, () => {
    const p = packet();
    mutate(p);
    assert.throws(() => validateResearchExecutionLaunch(p), /retained (launch|task) control/);
  });
}

for (const [kind, mutate] of [
  ['root', observation => { observation.object.fileId = '9999'; }],
  ['private-git', observation => { observation.path.base64 = 'A' + observation.path.base64.slice(1); }],
]) {
  test(`allocation rejects rehashed ${kind} observation drift`, () => {
    const p = packet();
    const {value} = p.phase3AttachmentPreparation.authorizationRow;
    for (const launch of [p.phase2Allocation.outcome.launchAfter, value.body.intent.controls.launch]) {
      mutate(launch.value.body.observedDirectories.find(observation => observation.kind === kind));
    }
    value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(value.body));
    assert.throws(() => validateResearchExecutionLaunch(p), /allocation directory observations/);
  });
}

for (const [name, mutate] of [
  ['duplicate', rows => { rows[1].resource = rows[0].resource; }],
  ['missing', rows => { rows.pop(); }],
]) {
  test(`assignment zero ledgers reject a ${name} resource`, () => {
    const p = packet();
    mutate(p.phase3AttachmentPreparation.assignmentZeroLedgers);
    assert.throws(() => validateResearchExecutionLaunch(p), /assignment zero ledger resources/);
  });
}

for (const [name, mutate] of [
  ['run parent', p => { p.phase4SpawnRunning.outcome.runAfter.value.body.parentSessionId = 'parent-9'; }],
  ['approval plan task', p => {
    p.approvalExecuting.planAfter.value.body.task.taskId = 'different-task';
    const {value} = p.phase3AttachmentPreparation.authorizationRow;
    value.body.intent.controls.plan = p.approvalExecuting.planAfter;
    value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(value.body));
  }],
  ['ordinary creation', p => { p.phase3AttachmentPreparation.ordinaryLineage.createdAt += ' drift'; }],
  ['attachment commit', p => { p.phase3AttachmentPreparation.attachmentRow.value.lastCommit.commitSequence = '9'; }],
]) {
  test(`source audit rejects mismatched ${name}`, () => {
    const p = packet();
    mutate(p);
    assert.throws(() => validateResearchExecutionLaunch(p), /retained (run|plan|ordinary creation|preparation commit)/);
  });
}

for (const [name, message, mutate] of [
  ['capacity witness', /retained capacity witness/, p => {
    p.phase1Reservation.capacityBlockedByLiveResearchChild.liveCompletedResearchChild.task.taskId = 'different-task';
  }],
  ['source pool family', /retained catalog pool membership/, p => {
    p.catalogAlignment.poolAttribution.childSourceRetainedBytes[0] = 'research_allocations';
  }],
  ['control pool family', /retained catalog pool membership/, p => {
    p.catalogAlignment.poolAttribution.childControlRetainedBytes.pop();
  }],
]) {
  test(`source audit rejects mismatched ${name}`, () => {
    const p = packet();
    mutate(p);
    assert.throws(() => validateResearchExecutionLaunch(p), message);
  });
}

function mutateMeasuredRun(p, row, ordinal, mutate) {
  const before = measureExecutionLaunchRow(row);
  const record = p.measurements.filter(entry => entry.table === row.table)[ordinal];
  assert.deepEqual(record, {table: row.table, key: row.key, ...before});
  mutate(row.value.body);
  Object.assign(record, measureExecutionLaunchRow(row));
}

for (const [name, mutate] of [
  ['blocker', body => { body.blockers.push({kind: 'source-changed'}); }],
  ['stage gate', body => { body.stageContinueRequired = true; }],
  ['clarification gate', body => { body.pendingClarification = {unanswered: true}; }],
]) {
  test(`initial approval rejects a retained ${name}`, () => {
    const p = packet();
    mutateMeasuredRun(p, p.approvalExecuting.runAfter, 0, mutate);
    assert.throws(() => validateResearchExecutionLaunch(p), /initial approval requires an executing run with clear gates/);
  });
}

for (const [phase, ordinal, select] of [
  ['allocation', 3, p => p.phase2Allocation.intent.runAfter],
  ['spawn', 6, p => p.phase4SpawnRunning.intent.runAfter],
]) {
  for (const [name, mutate] of [
    ['cancelled state', body => { body.state = 'cancelled'; }],
    ['blocker', body => { body.blockers.push({kind: 'launch-interrupted'}); }],
    ['stage gate', body => { body.stageContinueRequired = true; }],
    ['clarification gate', body => { body.pendingClarification = {unanswered: true}; }],
  ]) {
    test(`${phase} intent rejects ${name}`, () => {
      const p = packet();
      mutateMeasuredRun(p, select(p), ordinal, mutate);
      assert.throws(() => validateResearchExecutionLaunch(p), /intent requires an executing run with clear gates/);
    });
  }
}

for (const [key, ordinal] of [['allocationFailureWhileActive', 8], ['spawnUnknownWhilePaused', 10]]) {
  for (const [name, mutate] of [
    ['missing', body => { body.blockers = []; }],
    ['wrong kind', body => { body.blockers[0].kind = 'source-changed'; }],
    ['wrong task', body => { body.blockers[0].task.taskId = 'different-task'; }],
  ]) {
    test(`${key} rejects a ${name} launch blocker`, () => {
      const p = packet();
      mutateMeasuredRun(p, p.interruptionsAndPrecedence[key].runAfter, ordinal, mutate);
      assert.throws(() => validateResearchExecutionLaunch(p), /retained launch interruption blocker/);
    });
  }
}

function replaceDigest(value, previous, next) {
  for (const [key, item] of Object.entries(value)) {
    if (item === previous) value[key] = next;
    else if (item && typeof item === 'object') replaceDigest(item, previous, next);
  }
}

function resealAllocationChain(p) {
  const allocation = p.phase2Allocation.outcome.allocationRow.value.body;
  const {worktreeBindingDigest, ...worktree} = allocation.allocatedWorktree;
  replaceDigest(p, worktreeBindingDigest, hash('orkworks.worktree-binding.v1\n' + canonical(worktree)));
  const {allocationDigest, ...allocationBody} = allocation;
  replaceDigest(p, allocationDigest, hash('orkworks.research-source-allocation.v1\n' + canonical(allocationBody)));
  const {attachmentRow, assignmentObjectRow, authorizationRow} = p.phase3AttachmentPreparation;
  const {attachmentDigest, ...attachment} = attachmentRow.value.body;
  replaceDigest(p, attachmentDigest, hash('orkworks.research-source-attachment.v1\n' + canonical(attachment)));
  replaceDigest(p, assignmentObjectRow.value.digest,
    hash('orkworks.research-execution-assignment-source.v1\n' + canonical(assignmentObjectRow.value.body)));
  authorizationRow.value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(authorizationRow.value.body));
}

test('allocation rejects a rehashed worktree from a foreign repository', () => {
  const p = packet();
  const {allocatedWorktree} = p.phase2Allocation.outcome.allocationRow.value.body;
  const repository = allocatedWorktree.repositoryBinding;
  repository.repositoryId = repository.repositoryId.slice(0, -1) + '2';
  repository.commonDirectoryObject.fileId = '99';
  const {bindingDigest, ...body} = repository;
  repository.bindingDigest = hash('orkworks.repository-binding.v1\n' + canonical(body));
  resealAllocationChain(p);
  assert.throws(() => validateResearchExecutionLaunch(p), /allocated worktree retained repository binding/);
});

test('allocation rejects a rehashed root outside the approved group path', () => {
  const p = packet();
  const {allocationRow} = p.phase2Allocation.outcome;
  const allocation = allocationRow.value.body;
  const root = {...allocation.allocatedWorktree.canonicalRoot, base64: Buffer.from('/execution/other').toString('base64')};
  allocation.allocatedWorktree.canonicalRoot = root;
  function updateRootObservations(value) {
    for (const [key, item] of Object.entries(value)) {
      if (key === 'observedDirectories') {
        const observation = item.find(entry => entry.kind === 'root');
        if (observation) observation.path = root;
      } else if (item && typeof item === 'object') updateRootObservations(item);
    }
  }
  updateRootObservations(p);
  resealAllocationChain(p);
  assert.throws(() => validateResearchExecutionLaunch(p), /allocated worktree approved group path/);
});

for (const [name, mutate] of [
  ['permit generation', body => { body.permit.sidecarGeneration = '0'.repeat(64); }],
  ['permit sequence', body => { body.permit.sequence = '0'; }],
  ['workspace', body => { body.intent.workspaceId = 'workspace-9'; }],
  ['captured storage epoch', body => { body.intent.expectedCommit.storageEpoch = '0'.repeat(64); }],
]) {
  test(`preparation rejects inconsistent rehashed ${name}`, () => {
    const p = packet();
    const {value} = p.phase3AttachmentPreparation.authorizationRow;
    mutate(value.body);
    value.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(value.body));
    assert.throws(() => validateResearchExecutionLaunch(p), /preparation (permit|workspace|captured storage epoch)/);
  });
}

for (const [name, mutate] of [
  ['blocker', body => { body.blockers.push({kind: 'source-changed', task: null}); }],
  ['stage gate', body => { body.stageContinueRequired = true; }],
  ['clarification gate', body => { body.pendingClarification = {unanswered: true}; }],
]) {
  test(`preparation rejects a rehashed captured run with a retained ${name}`, () => {
    const p = packet();
    const phase = p.phase3AttachmentPreparation;
    const run = p.phase2Allocation.outcome.runAfter;
    mutateMeasuredRun(p, run, 4, mutate);
    const authorization = phase.authorizationRow.value;
    authorization.body.intent.controls.run = run;
    authorization.digest = hash('orkworks.research-preparation-authorization.v1\n' + canonical(authorization.body));
    phase.suppliedJointPartsBytes = Buffer.byteLength(canonical({authorization, ordinaryMember: phase.ordinaryMember}));
    Object.assign(p.measurements.find(row => row.table === phase.authorizationRow.table),
      measureExecutionLaunchRow(phase.authorizationRow));
    assert.throws(() => validateResearchExecutionLaunch(p), /preparation requires an executing run with clear gates/);
  });
}

for (const [name, select] of [
  ['reservation', p => p.phase1Reservation.reservationRow],
  ['allocation', p => p.phase2Allocation.outcome.allocationRow],
  ['attachment', p => p.phase3AttachmentPreparation.attachmentRow],
  ['assignment object', p => p.phase3AttachmentPreparation.assignmentObjectRow],
  ['authorization', p => p.phase3AttachmentPreparation.authorizationRow],
]) {
  test(`retained ${name} rejects the wrong metadata family`, () => {
    const p = packet();
    const row = select(p);
    const measured = p.measurements.find(entry => entry.table === row.table);
    row.table = 'research_session_states';
    measured.table = row.table;
    assert.throws(() => validateResearchExecutionLaunch(p), /metadata family/);
  });
}

test('ordinary preparation rejects a shared unsupported linkage version', () => {
  const p = packet();
  const {ordinaryMember, ordinaryLineage} = p.phase3AttachmentPreparation;
  ordinaryMember.schemaVersion = ordinaryLineage.linkage.schemaVersion = 9;
  assert.throws(() => validateResearchExecutionLaunch(p), /ordinary preparation linkage version/);
});

for (const [name, mutate] of [
  ['current input', run => { run.currentInput.inputDigest = '0'.repeat(64); }],
  ['current plan', run => { run.currentPlan.planId = 'foreign-plan'; }],
  ['run identity', run => { run.parentSessionId = 'parent-9'; }],
  ['run version', run => { run.runVersion++; }],
  ['retained blocker', run => { run.blockers.push({kind: 'source-changed'}); }],
]) {
  test(`same-plan reapproval rejects a mismatched prestate ${name}`, () => {
    const p = packet();
    mutate(p.approvalExecuting.reapproval.runBefore);
    assert.throws(() => validateResearchExecutionLaunch(p), /retained reapproval prestate/);
  });
}

test('width validator enforces 1 MiB ordinary joint-job ceiling and 4 KiB runtime cap', () => {
  const p = packet();
  const rt = p.phase4SpawnRunning.outcome.runtimeRow;
  assert.doesNotThrow(() => validateExecutionLaunchWidths(rt, 1048576));
  assert.throws(() => validateExecutionLaunchWidths(rt, 1048577), /joint-job/);
  const bigRt = structuredClone(rt);
  bigRt.value.body.attachmentId = 'x'.repeat(4096);
  assert.throws(() => validateExecutionLaunchWidths(bigRt, 1024), /wrapper limit/);
});

test('supplied-fact oracles enforce reservation retry, capacity, drift, worktree, precedence, end, and resume rules', () => {
  const p = packet();
  const req = p.phase1Reservation.logicalInput;
  const existing = p.phase1Reservation.reservationRow.value.body;
  const baseFacts = {
    parentBearer: 'supplied-current-parent',
    grantState: 'active',
    grantMatchesPlan: true,
    grantApproval: existing.approval,
    planResearchBinding: existing.researchBinding,
    currentSelectorBinding: existing.researchBinding,
    runState: 'executing',
    runVersion: 52,
    taskVersion: 1,
    blockersCount: 0,
    stageContinueRequired: false,
    pendingClarification: null,
    priorResearchSettled: true,
    profileQualification: 'supplied-verified-741',
    derivedRunUsage: 0,
    runMaxParallelChildren: 1,
    derivedPlanUsage: 0,
    planMaxParallelChildren: 1,
  };

  // Fresh reservation succeeds with zero collections/expectations
  assert.deepEqual(checkExecutionReservation(req, null, baseFacts), {
    kind: 'new-reservation',
    collectionsTouched: false,
    expectationsCreated: 0,
  });

  // Idempotent retry succeeds even when live taskVersion/runVersion have advanced
  assert.deepEqual(
    checkExecutionReservation(req, existing, {...baseFacts, taskVersion: 7, runVersion: 58}),
    {kind: 'idempotent-retry', reservation: existing},
  );

  // Conflicting retry parameter denies
  assert.throws(
    () =>
      checkExecutionReservation(
        {...req, expectedTaskVersion: 2},
        existing,
        {...baseFacts, taskVersion: 7, runVersion: 58},
      ),
    /retry conflict: expectedTaskVersion/,
  );

  // Run-wide capacity blocked by live completed research child
  assert.throws(
    () => checkExecutionReservation(req, null, {...baseFacts, derivedRunUsage: 1}),
    /run-wide live-child capacity exceeded/,
  );

  // Stale researchBinding after late research report denies reservation
  assert.throws(
    () =>
      checkExecutionReservation(req, null, {
        ...baseFacts,
        currentSelectorBinding: {...existing.researchBinding, summary: null},
      }),
    /stale researchBinding/,
  );

  // Missing grant or unverified #741 profile denies reservation
  assert.throws(() => checkExecutionReservation(req, null, {...baseFacts, grantState: 'paused'}), /PlanExecutionGrant/);
  assert.throws(
    () => checkExecutionReservation(req, null, {...baseFacts, profileQualification: 'none'}),
    /#741/,
  );

  // Cross-plan worktree group reuse denied
  const execGroup = p.phase2Allocation.outcome.allocationRow.value.body.group;
  assert.equal(checkExecutionAllocation(execGroup, ['prefix-research'], {newlyCreatedPlanOwned: true}), 'allocated');
  assert.throws(
    () => checkExecutionAllocation({groupId: 'prefix-research'}, ['prefix-research'], {newlyCreatedPlanOwned: true}),
    /cross-plan/,
  );

  // Interruption precedence: cancelled stays cancelled, paused stays paused, executing -> blocked
  const blocker = {id: 'b1', kind: 'launch-interrupted'};
  assert.equal(checkExecutionInterruptionPrecedence({state: 'cancelled'}, blocker).state, 'cancelled');
  assert.equal(
    checkExecutionInterruptionPrecedence({state: 'paused', pauseReason: 'parent_ended', resumeTarget: 'executing'}, blocker)
      .state,
    'paused',
  );
  assert.equal(checkExecutionInterruptionPrecedence({state: 'executing'}, blocker).state, 'blocked');

  // Ordinary end: running -> ended (releases capacity), interrupted -> interrupted (holds capacity)
  assert.deepEqual(checkExecutionOrdinaryEnd('running'), {
    launchPhase: 'ended',
    sessionState: 'terminal',
    capacityReleased: true,
  });
  assert.deepEqual(checkExecutionOrdinaryEnd('interrupted'), {
    launchPhase: 'interrupted',
    sessionState: 'terminal',
    capacityReleased: false,
  });

  // Resume classification & closed InterruptedStage mapping
  assert.equal(
    checkExecutionResumeClassification({reserved: false, bindingCurrent: true}).nextState,
    'awaiting_resume_approval',
  );
  assert.equal(checkExecutionResumeClassification({reserved: false, bindingCurrent: false}).nextState, 'assessing');
  assert.equal(checkExecutionResumeClassification({reserved: true, launchPhase: 'ended'}).nextState, 'executing');
  assert.equal(checkExecutionResumeClassification({reserved: true, launchPhase: 'reserved'}).interruptedAt, 'allocation');
  assert.equal(checkExecutionResumeClassification({reserved: true, launchPhase: 'allocated'}).interruptedAt, 'attachment');
  assert.equal(checkExecutionResumeClassification({reserved: true, launchPhase: 'prepared'}).interruptedAt, 'spawn');
  assert.equal(checkExecutionResumeClassification({reserved: true, launchPhase: 'spawn-pending'}).interruptedAt, 'spawn');
});
