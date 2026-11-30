// Decoded finite documentation samples and supplied-fact oracles only.
// No wire decoder, publisher, credential validator, runtime reducer or store.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {canonical, hash, exact} from './root-bootstrap-components.mjs';
import {validateResearchPrefix} from './research-prefix-components.mjs';
import {validateResearchExecution} from './research-execution-components.mjs';

const prefixRaw = readFileSync(new URL('research-prefix-components.json', import.meta.url));
const execRaw = readFileSync(new URL('research-execution-components.json', import.meta.url));
const prefix = JSON.parse(prefixRaw);
const execPkg = JSON.parse(execRaw);

const same = (a, b, label) => assert.deepEqual(a, b, label);
const clone = structuredClone;
const size = x => Buffer.byteLength(canonical(x));
const digest = (name, x) => hash(`${name}\n${canonical(x)}`);

const CAPS = {
  research_run_controls: 1048576,
  research_plan_controls: 16384,
  research_task_controls: 16384,
  research_launch_controls: 32768,
  research_session_states: 16384,
  research_execution_reservations: 16384,
  research_allocations: 16384,
  research_attachments: 16384,
  research_runtime_attachments: 4096,
  research_objects: 2097152,
  research_preparation_authorizations: 2097152,
};

export function measureExecutionLaunchRow(r) {
  const value = clone(r.value);
  delete value.lastCommit;
  if (value.receipt && typeof value.receipt === 'object') {
    delete value.receipt.commit;
  }
  return {
    chargeBytes: size({key: r.key, value}),
    wrapperBytes: size({key: r.key, value: r.value}),
  };
}

export function validateExecutionLaunchWidths(r, jobBytes) {
  assert(Object.hasOwn(CAPS, r.table), `supported family: ${r.table}`);
  assert(size({key: r.key, value: r.value}) <= CAPS[r.table], `complete wrapper limit for ${r.table}`);
  assert(
    Number.isSafeInteger(jobBytes) && jobBytes >= 0 && jobBytes <= 1048576,
    'independent 1 MiB ordinary joint-job limit',
  );
}

function validatePreparedRuntime(row, assignmentIdentity, attachmentId, phase) {
  const {sidecarGeneration, launchGeneration} = row.value.body;
  same(row.value.body, {
    schemaVersion: 1, kind: 'child', assignmentIdentity, attachmentId, sidecarGeneration, launchGeneration,
  }, `${phase} runtime body prepared child`);
  const key = {
    kind: 'child', workspaceId: assignmentIdentity.workspaceId, runId: assignmentIdentity.runId,
    sessionId: assignmentIdentity.childSessionId, sidecarGeneration, launchGeneration,
  };
  same(row.key, key, `${phase} runtime key prepared child`);
  assert.equal(row.table, 'research_runtime_attachments');
  const attachmentDigest = digest('orkworks.research-source-runtime-attachment.v1', row.value.body);
  assert.equal(row.value.digest, attachmentDigest);
  return {...key, attachmentDigest};
}

function validatePreparedSession(row, preparedChild, {state, producerRevision, runtime}, phase) {
  assert.equal(row.table, 'research_session_states');
  same(row.key, preparedChild.task, `${phase} session key prepared child`);
  const {runtime: actualRuntime, ...body} = row.value.body;
  same(body, {...preparedChild, state, producerRevision}, `${phase} session body prepared child`);
  same(actualRuntime, runtime, `${phase} session runtime attachment`);
}

function validateControlRow(row, family, key, body, label) {
  same({table: row.table, key: row.key, body: row.value.body}, {table: family, key, body}, label);
}

function validateExecutingGates(row, phase) {
  const {state, blockers, stageContinueRequired, pendingClarification} = row.value.body;
  same({state, blockers, stageContinueRequired, pendingClarification}, {
    state: 'executing', blockers: [], stageContinueRequired: false, pendingClarification: null,
  }, `${phase} requires an executing run with clear gates`);
}

export function validateResearchExecutionLaunch(p) {
  exact(
    p,
    'prefixSha256 executionProposalSha256 assumptions approvalExecuting phase1Reservation ' +
      'phase2Allocation phase3AttachmentPreparation phase4SpawnRunning ordinaryLifecycle ' +
      'interruptionsAndPrecedence catalogAlignment measurements',
  );
  assert.equal(p.prefixSha256, hash(prefixRaw), 'prefix oracle sha256');
  assert.equal(p.executionProposalSha256, hash(execRaw), 'execution proposal oracle sha256');
  validateResearchPrefix(prefix);
  validateResearchExecution(execPkg);

  same(
    p.assumptions,
    [
      'separate decoded examples, not a store or legal event history',
      'current Main/parent authority, epoch, owner, lease, health, rate and shown context supplied, never authenticated here',
      'PlanExecutionGrant and execution-child result reporting credentials are volatile server-held facts represented as label assertions only, never persisted or serialized',
      '#741 execution role/profile capability qualification, native worktree allocation, PTY spawn, paired H/G commit cutoffs, complete memberships, ledgers and actual effects remain supplied and unqualified',
    ],
    'qualification boundary',
  );

  const proposal = execPkg.proposal.source;
  const execPlanRef = execPkg.approval.request.plan;
  const execTask = execPkg.publicationEffects.taskControl.value.body.task;
  const execApprovalRef = execPkg.approval.planAfter.value.body.latestApproval;
  const parentRow = prefix.runtimeHistory[0];
  const parentRef = {...parentRow.key, attachmentDigest: parentRow.value.digest};

  // 0. Exact approval -> positive `executing` state + same-plan reapproval
  const ae = p.approvalExecuting;
  assert.equal(ae.runAfter.value.body.state, 'executing', 'positive executing writer on approval');
  assert.equal(ae.runAfter.value.body.runVersion, 52);
  same(ae.runAfter.value.body.currentPlan, execPlanRef);
  assert.equal(ae.runAfter.value.body.pendingPlan, null);
  assert.equal(ae.runAfter.value.body.pauseReason, null);
  assert.equal(ae.runAfter.value.body.resumeTarget, null);
  assert.equal(ae.planAfter.value.body.status, 'active');
  assert.equal(ae.planAfter.value.body.planVersion, 2);
  same(ae.planAfter.value.body.latestApproval, execApprovalRef);
  same(ae.grantLabels, {grantState: 'active', grantSource: 'supplied-fresh-volatile', serialized: false});

  const re = ae.reapproval;
  const originalRunVersion = ae.runAfter.value.body.runVersion;
  same(re.runBefore, {
    ...re.runAfter.value.body, runVersion: originalRunVersion,
    state: 'awaiting_resume_approval', resumeTarget: 'executing',
  }, 'retained reapproval prestate must preserve the same run, plan, and input');
  assert.equal(re.runAfter.value.body.runVersion, originalRunVersion + 1, 'reapproval advances the run version once');
  assert.equal(re.runAfter.value.body.pendingPlan, null, 'same-plan reapproval carries no pending plan');
  validateExecutingGates(re.runAfter, 'same-plan reapproval');
  assert.equal(re.runAfter.value.body.pauseReason, null, 'reapproval clears pauseReason');
  assert.equal(re.runAfter.value.body.resumeTarget, null, 'reapproval clears resumeTarget');
  assert.equal(re.planAfter.value.body.status, 'active', 'reapproval restores active plan status');
  same(re.planAfter.value.body.latestApproval, re.newApprovalRef, 'reapproval updates latestApproval');

  // 1. Phase 1 — Execution reservation
  const p1 = p.phase1Reservation;
  assert.equal(p1.domain, 'orkworks.research-execution-source-reservation.v1');
  assert.equal(p1.reservationRow.table, 'research_execution_reservations', 'reservation metadata family');
  const resBody = p1.reservationRow.value.body;
  exact(
    resBody,
    'schemaVersion task researchBinding reservationId childSessionId configurationId ' +
      'configurationDigest approval expectedTaskVersion assignmentTaskVersion reservationDigest',
  );
  assert(!('scope' in resBody), 'execution reservation carries no ResearchScopeRef');
  same(p1.reservationRow.key, execTask);
  same(resBody.task, execTask);
  same(resBody.researchBinding, proposal.researchBinding);
  assert.equal(resBody.configurationId, proposal.task.configuration.configurationId);
  assert.equal(resBody.configurationDigest, proposal.task.configuration.configurationDigest);
  same(resBody.approval, execApprovalRef);
  assert.equal(resBody.expectedTaskVersion, execPkg.publicationEffects.taskControl.value.body.taskVersion);
  same(p1.logicalInput, {
    task: resBody.task, configuration: proposal.task.configuration,
    expectedRunVersion: ae.runAfter.value.body.runVersion, expectedTaskVersion: resBody.expectedTaskVersion,
  }, 'reservation input retained approval and reservation');
  assert.equal(resBody.assignmentTaskVersion, resBody.expectedTaskVersion + 1);
  const resForHash = clone(resBody);
  delete resForHash.reservationDigest;
  assert.equal(
    resBody.reservationDigest,
    digest('orkworks.research-execution-source-reservation.v1', resForHash),
    'execution reservation digest',
  );
  const resRef = {
    task: execTask,
    reservationId: resBody.reservationId,
    reservationDigest: resBody.reservationDigest,
  };
  assert.equal(p1.taskAfter.value.body.status, 'launching');
  assert.equal(p1.taskAfter.value.body.taskVersion, 2);
  same(p1.taskAfter.value.body.reservation, resRef);
  assert.equal(p1.launchAfter.value.body.phase, 'reserved');
  same(p1.launchAfter.value.body.admission, {
    approval: execApprovalRef,
    parentRuntime: parentRef,
    expectedTaskVersion: 1,
    assignmentTaskVersion: 2,
  });
  assert.equal(p1.runAfter.value.body.runVersion, 53);
  assert.equal(p1.runAfter.value.body.state, 'executing');
  same(
    p1.collectionEffect,
    {collectionsTouched: false, expectationsCreated: 0, researchReportCapabilityIssued: false},
    'explicit zero-collection rule for execution tasks',
  );
  same(p1.capacityBlockedByLiveResearchChild, {
    runMaxParallelChildren: prefix.chain.startup.context.run.maxParallelChildren,
    planMaxParallelChildren: proposal.maxParallelChildren,
    liveCompletedResearchChild: {
      task: prefix.chain.reservation.task, taskStatus: 'reported_complete', sessionState: 'nonterminal',
    },
    expected: 'deny-capacity-exceeded/never-terminate-live-research-child',
  }, 'retained capacity witness');
  const retry = p1.idempotentRetry;
  exact(retry.submittedInput, 'task configuration expectedRunVersion expectedTaskVersion');
  same(checkExecutionReservation(retry.submittedInput, resBody, {
    parentBearer: 'supplied-current-parent', grantState: 'active', grantMatchesPlan: true,
    grantApproval: execApprovalRef, planResearchBinding: proposal.researchBinding,
  }), {kind: 'idempotent-retry', reservation: retry.returnedReservation}, 'read-only original reservation retry');

  // 2. Phase 2 — Plan-owned worktree allocation (intent -> outcome)
  const p2 = p.phase2Allocation;
  validateExecutingGates(p2.intent.runAfter, 'allocation intent');
  assert.equal(p2.intent.launchAfter.value.body.phase, 'allocating');
  assert.equal(p2.intent.taskAfter.value.body.taskVersion, 3);
  assert.equal(p2.intent.runAfter.value.body.runVersion, 54);

  assert.equal(p2.outcome.allocationRow.table, 'research_allocations', 'allocation metadata family');
  const allocBody = p2.outcome.allocationRow.value.body;
  exact(allocBody, 'schemaVersion reservation allocationId group allocatedWorktree allocationDigest');
  same(p2.outcome.allocationRow.key, resRef);
  same(allocBody.reservation, resRef);
  same(allocBody.group, proposal.task.group);
  same(allocBody.allocatedWorktree.canonicalRoot, proposal.task.group.absolutePath, 'allocated worktree approved group path');
  same(allocBody.allocatedWorktree.repositoryBinding, prefix.chain.allocation.allocatedWorktree.repositoryBinding,
    'allocated worktree retained repository binding');
  assert.notEqual(
    allocBody.group.groupId,
    prefix.chain.allocation.group.groupId,
    'independent execution worktree group (no research reuse)',
  );
  const wtForHash = clone(allocBody.allocatedWorktree);
  delete wtForHash.worktreeBindingDigest;
  assert.equal(
    allocBody.allocatedWorktree.worktreeBindingDigest,
    digest('orkworks.worktree-binding.v1', wtForHash),
    'worktree binding digest',
  );
  const allocForHash = clone(allocBody);
  delete allocForHash.allocationDigest;
  assert.equal(
    allocBody.allocationDigest,
    digest('orkworks.research-source-allocation.v1', allocForHash),
    'reused research-source-allocation digest',
  );
  const allocRef = {
    reservation: resRef,
    allocationId: allocBody.allocationId,
    allocationDigest: allocBody.allocationDigest,
  };
  assert.equal(p2.outcome.launchAfter.value.body.phase, 'allocated');
  same(p2.outcome.launchAfter.value.body.allocation, allocRef);
  const worktree = allocBody.allocatedWorktree;
  const observedDirectories = [
    {kind: 'private-git', path: worktree.canonicalPrivateGitDirectory, object: worktree.privateGitDirectoryObject},
    {kind: 'root', path: worktree.canonicalRoot, object: worktree.rootObject},
  ];
  same(p2.outcome.launchAfter.value.body.observedDirectories, observedDirectories, 'allocation directory observations');
  assert.equal(p2.outcome.taskAfter.value.body.taskVersion, 4);
  assert.equal(p2.outcome.runAfter.value.body.runVersion, 55);

  // 3. Phase 3 — Paired attachment & preparation authorization
  const p3 = p.phase3AttachmentPreparation;
  const idP = p3.assignmentIdentity;
  same(idP, {
    kind: 'child', ...execTask, taskVersion: resBody.assignmentTaskVersion,
    reservationId: resBody.reservationId, parentSessionId: parentRef.sessionId,
    childSessionId: resBody.childSessionId, ...proposal.task.configuration,
  }, 'frozen assignment identity from the retained reservation and configuration');

  assert.equal(p3.attachmentRow.table, 'research_attachments', 'attachment metadata family');
  const attachBody = p3.attachmentRow.value.body;
  exact(attachBody, 'schemaVersion attachmentId reservation allocation assignmentIdentity attachmentDigest');
  assert.equal(p3.attachmentRow.key, idP.childSessionId);
  same(attachBody.reservation, resRef);
  same(attachBody.allocation, allocRef);
  same(attachBody.assignmentIdentity, idP);
  const attachForHash = clone(attachBody);
  delete attachForHash.attachmentDigest;
  assert.equal(
    attachBody.attachmentDigest,
    digest('orkworks.research-source-attachment.v1', attachForHash),
    'reused research-source-attachment digest',
  );

  assert.equal(p3.assignmentObjectRow.table, 'research_objects', 'assignment object metadata family');
  const assignBody = p3.assignmentObjectRow.value.body;
  same(assignBody, {
    schemaVersion: 1, assignmentIdentity: idP, plan: execPlanRef,
    configuration: proposal.task.configuration, researchBinding: resBody.researchBinding,
    approval: resBody.approval, reservation: resRef, allocation: allocRef,
    attachmentId: attachBody.attachmentId,
    criteria: prefix.chain.assignment.criteria, rubric: prefix.chain.assignment.rubric,
  }, 'assignment source retained records');
  same(p3.assignmentObjectRow.key, {kind: 'research-execution-assignment-source', identity: idP});
  const expectedAssignDigest = digest('orkworks.research-execution-assignment-source.v1', assignBody);
  assert.equal(p3.assignmentObjectRow.value.digest, expectedAssignDigest, 'execution assignment digest');

  assert.equal(p3.authorizationRow.table, 'research_preparation_authorizations', 'authorization metadata family');
  const authVal = p3.authorizationRow.value;
  exact(authVal, 'body digest lastCommit');
  same(p3.authorizationRow.key, idP);
  assert.equal(authVal.digest, digest('orkworks.research-preparation-authorization.v1', authVal.body));
  exact(authVal.body, 'schemaVersion permit intent');
  assert.equal(authVal.body.schemaVersion, 1);
  const {permit, intent} = authVal.body;
  exact(permit, 'sidecarGeneration sequence');
  assert.equal(permit.sidecarGeneration, parentRef.sidecarGeneration, 'preparation permit parent generation');
  assert.match(permit.sequence, /^[1-9][0-9]{0,19}$/, 'preparation permit positive canonical sequence');
  assert(BigInt(permit.sequence) <= 18446744073709551615n, 'preparation permit sequence range');
  assert.equal(intent.workspaceId, idP.workspaceId, 'preparation workspace matches the retained assignment');
  same([intent.expectedCommit.storageEpoch, authVal.lastCommit.storageEpoch],
    [intent.storageEpoch, intent.storageEpoch], 'preparation captured storage epoch');
  exact(
    intent,
    'workspaceId storageEpoch admissionEpoch expectedCommit ordinary assignmentIdentity ' +
      'authority attachment producerSource controls',
  );
  same(intent.assignmentIdentity, idP, 'preparation intent retained assignment');
  same(intent.attachment, {
    childSessionId: idP.childSessionId, attachmentId: attachBody.attachmentId,
    attachmentDigest: attachBody.attachmentDigest,
  }, 'preparation intent retained attachment');
  same(intent.controls, {
    run: p2.outcome.runAfter, plan: ae.planAfter, task: p2.outcome.taskAfter, launch: p2.outcome.launchAfter,
  }, 'preparation intent retained control snapshots');
  assert.equal(intent.authority.kind, 'original-parent-research-execution-source');
  same(intent.authority.parentRuntime, parentRef);
  same(
    intent.producerSource,
    {key: {kind: 'research-execution-assignment-source', identity: idP}, digest: expectedAssignDigest},
    'nested ObjectRef {key:{kind,identity},digest} for producerSource',
  );
  validateExecutingGates(intent.controls.run, 'preparation');
  assert.equal(intent.controls.plan.value.body.status, 'active');
  assert.equal(intent.controls.task.value.body.status, 'launching');
  assert.equal(intent.controls.launch.value.body.phase, 'allocated');
  assert.equal(intent.controls.launch.value.body.attachmentId, null);
  assert.equal(intent.controls.launch.value.body.spawnRuntime, null);

  same(p3.dispatch, {
    commandKind: 'research-execution-source-attach',
    claim: null,
    authorityKind: 'original-parent-research-execution-source',
    producerSourceKind: 'research-execution-assignment-source',
    ordinarySchemaVersion: 2,
  });
  exact(p3.ordinaryMember, 'schemaVersion assignmentIdentity attachmentId assignmentSourceDigest preparationCommit');
  assert.equal(p3.ordinaryMember.schemaVersion, 1, 'ordinary preparation linkage version');
  same(p3.ordinaryMember.assignmentIdentity, idP, 'ordinary member frozen assignment');
  assert.equal(p3.ordinaryMember.attachmentId, attachBody.attachmentId, 'ordinary member attachment');
  assert.equal(p3.ordinaryMember.assignmentSourceDigest, expectedAssignDigest);
  same(p3.ordinaryMember.preparationCommit, authVal.lastCommit);
  same(p3.ordinaryLineage, {
    createdAt: intent.ordinary.createdAt, linkage: p3.ordinaryMember,
  }, 'retained ordinary creation and preparation lineage');
  for (const row of [p3.attachmentRow, p3.assignmentObjectRow, p3.sessionAfter, p3.launchAfter, p3.taskAfter, p3.runAfter]) {
    same(row.value.lastCommit, authVal.lastCommit, 'retained preparation commit');
  }
  const ledgerResources = [
    'assignment-record-bytes', 'evaluation-artifact-bytes', 'evaluation-artifact-read-bytes',
    'reporting-receipt-bytes', 'result-payload-bytes',
  ];
  const ledgers = [...p3.assignmentZeroLedgers].sort((a, b) => Buffer.compare(Buffer.from(a.resource), Buffer.from(b.resource)));
  same(ledgers, ledgerResources.map(resource => ({resource, used: '0', reserved: '0'})), 'assignment zero ledger resources');
  const preparedChild = {
    schemaVersion: 1, task: execTask, reservation: resRef, assignmentIdentity: idP,
    attachmentId: attachBody.attachmentId, sessionId: idP.childSessionId,
  };
  validatePreparedSession(p3.sessionAfter, preparedChild, {
    state: 'prepared', producerRevision: '1', runtime: null,
  }, 'prepared');
  assert.equal(p3.launchAfter.value.body.phase, 'prepared');
  assert.equal(p3.launchAfter.value.body.attachmentId, attachBody.attachmentId);
  assert.equal(p3.launchAfter.value.body.spawnRuntime, null);
  assert.equal(p3.taskAfter.value.body.taskVersion, 5);
  assert.equal(p3.runAfter.value.body.runVersion, 56);
  const jointBytes = size({authorization: authVal, ordinaryMember: p3.ordinaryMember});
  assert.equal(p3.suppliedJointPartsBytes, jointBytes);
  assert(jointBytes <= 1048576, '1 MiB ordinary joint-job ceiling');

  // 4. Phase 4 — Spawn intent & running-bridge outcome
  const p4 = p.phase4SpawnRunning;
  validateExecutingGates(p4.intent.runAfter, 'spawn intent');
  assert.equal(p4.intent.runtimeAttachmentInserted, false, 'no runtime attachment at intent time');
  assert.equal(p4.intent.launchAfter.value.body.phase, 'spawn-pending');
  assert.equal(p4.intent.taskAfter.value.body.taskVersion, 6);
  assert.equal(p4.intent.runAfter.value.body.runVersion, 57);

  const rt1 = p4.outcome.runtimeRow;
  const reservedSpawn = p4.intent.launchAfter.value.body.spawnRuntime;
  for (const [representation, {sidecarGeneration, launchGeneration}] of [
    ['key', rt1.key], ['body', rt1.value.body],
  ]) {
    same({sidecarGeneration, launchGeneration}, reservedSpawn, `initial runtime ${representation} and reserved spawn`);
  }
  assert(size({key: rt1.key, value: rt1.value}) <= 4096, '4 KiB runtime attachment wrapper cap');
  const spawnRuntime = validatePreparedRuntime(rt1, idP, attachBody.attachmentId, 'spawn');
  validatePreparedSession(p4.outcome.sessionAfter, preparedChild, {
    state: 'nonterminal', producerRevision: '2', runtime: spawnRuntime,
  }, 'spawned');
  assert.equal(p4.outcome.launchAfter.value.body.phase, 'running');
  same(p4.outcome.launchAfter.value.body.spawnRuntime, reservedSpawn);
  assert.equal(p4.outcome.taskAfter.value.body.status, 'running');
  assert.equal(p4.outcome.taskAfter.value.body.taskVersion, 7);
  assert.equal(p4.outcome.runAfter.value.body.runVersion, 58);
  same([retry.liveRunVersionAtRetry, retry.liveTaskVersionAtRetry], [
    p4.outcome.runAfter.value.body.runVersion, p4.outcome.taskAfter.value.body.taskVersion,
  ], 'reservation retry captures the advanced live versions');
  same(p4.outcome.startupDelivery, {
    framing: 'ORKWORKS CHILD INSTRUCTIONS v1',
    retainedResearchInputIncluded: false,
    researchReportCapabilityIssued: false,
    resultReportingCredential: 'supplied-volatile-separate-from-bearer',
  });

  // 5. Ordinary lifecycle (normal end, interrupted end, UI resume)
  const ol = p.ordinaryLifecycle;
  validatePreparedSession(ol.normalEnd.sessionAfter, preparedChild, {
    state: 'terminal', producerRevision: '3', runtime: spawnRuntime,
  }, 'ended');
  assert.equal(ol.normalEnd.launchAfter.value.body.phase, 'ended');
  assert.equal(ol.normalEnd.capacityReleased, true);
  assert.equal(ol.normalEnd.impliesReportedComplete, false);

  assert.equal(ol.interruptedEnd.launchPhaseBefore, 'interrupted');
  assert.equal(ol.interruptedEnd.launchPhaseAfter, 'interrupted');
  assert.equal(ol.interruptedEnd.capacityReleased, false);
  assert.equal(ol.interruptedEnd.requiredRecovery, 'observe-terminal');

  const rt2 = ol.uiResume.runtimeRow;
  assert.notEqual(rt2.key.launchGeneration, rt1.key.launchGeneration, 'UI resume gets a fresh launchGeneration');
  const resumedRuntime = validatePreparedRuntime(rt2, idP, attachBody.attachmentId, 'UI resume');
  validatePreparedSession(ol.uiResume.sessionAfter, preparedChild, {
    state: 'nonterminal', producerRevision: '4', runtime: resumedRuntime,
  }, 'resumed');
  same(
    ol.uiResume.launchAfter.value.body.spawnRuntime,
    p4.outcome.launchAfter.value.body.spawnRuntime,
    'UI resume preserves frozen original spawnRuntime',
  );
  assert.equal(ol.uiResume.restoresRevokedGrant, false);

  // 6. Interruptions, terminal/pause precedence & catalog alignment
  const ip = p.interruptionsAndPrecedence;
  assert.equal(ip.allocationFailureWhileActive.launchAfter.value.body.phase, 'interrupted');
  assert.equal(ip.allocationFailureWhileActive.launchAfter.value.body.interruptedAt, 'allocation');
  assert.equal(ip.allocationFailureWhileActive.runAfter.value.body.state, 'blocked');
  assert.equal(ip.spawnUnknownWhileCancelled.runAfter.value.body.state, 'cancelled', 'absorbing cancelled preserved');
  assert.equal(ip.spawnUnknownWhilePaused.runAfter.value.body.state, 'paused', 'concurrent pause preserved');
  assert.equal(ip.spawnUnknownWhilePaused.runAfter.value.body.resumeTarget, 'executing');
  for (const {runAfter} of [ip.allocationFailureWhileActive, ip.spawnUnknownWhilePaused]) {
    assert(runAfter.value.body.blockers.some(blocker => {
      if (blocker.kind !== 'launch-interrupted') return false;
      return canonical(blocker.task) === canonical(execTask);
    }), 'retained launch interruption blocker must name the exact execution task');
  }
  same(ip.spawnUnknownWhileCancelled.runAfter.value.body.blockers, [], 'cancelled witness receives no new blocker');
  assert.equal(ip.lateReportAfterExecutionLaunch.runAfter.value.body.state, 'blocked');
  assert.equal(ip.lateReportAfterExecutionLaunch.runAfter.value.body.blockers[0].kind, 'source-changed');
  assert.equal(ip.lateReportAfterExecutionLaunch.killsOrReconfiguresRunningChild, false);
  same(ip.resumeInterruptedStageMap, {
    reserved: 'allocation',
    allocating: 'allocation',
    allocated: 'attachment',
    prepared: 'spawn',
    spawnPending: 'spawn',
  });

  // Anchor every decoded control snapshot to the same original admission and retained child.
  const admission = {
    approval: execApprovalRef, parentRuntime: parentRef,
    expectedTaskVersion: resBody.expectedTaskVersion, assignmentTaskVersion: resBody.assignmentTaskVersion,
  };
  const reserved = {
    schemaVersion: 1, task: execTask, reservation: resRef, admission,
    allocation: null, attachmentId: null, spawnRuntime: null, observedDirectories: [],
    interruptedAt: null, reasonCode: null,
  };
  const allocated = {...reserved, allocation: allocRef, observedDirectories};
  const prepared = {...allocated, attachmentId: attachBody.attachmentId};
  const spawned = {...prepared, spawnRuntime: reservedSpawn};
  const launchRows = [
    [p1.launchAfter, reserved, 'reserved'],
    [p2.intent.launchAfter, reserved, 'allocating'],
    [p2.outcome.launchAfter, allocated, 'allocated'],
    [p3.launchAfter, prepared, 'prepared'],
    [p4.intent.launchAfter, spawned, 'spawn-pending'],
    [p4.outcome.launchAfter, spawned, 'running'],
    [ol.normalEnd.launchAfter, spawned, 'ended'],
    [ol.uiResume.launchAfter, spawned, 'running'],
    [ip.allocationFailureWhileActive.launchAfter, {...reserved, interruptedAt: 'allocation', reasonCode: 'native-failure'}, 'interrupted'],
    [ip.spawnUnknownWhileCancelled.launchAfter, {...spawned, interruptedAt: 'spawn', reasonCode: 'disposition-unknown'}, 'interrupted'],
    [ip.spawnUnknownWhilePaused.launchAfter, {...spawned, interruptedAt: 'spawn', reasonCode: 'disposition-unknown'}, 'interrupted'],
  ];
  for (const [row, fields, phase] of launchRows) {
    validateControlRow(row, 'research_launch_controls', execTask, {...fields, phase}, `retained launch control: ${phase}`);
  }
  for (const [index, row] of [
    p1.taskAfter, p2.intent.taskAfter, p2.outcome.taskAfter,
    p3.taskAfter, p4.intent.taskAfter, p4.outcome.taskAfter,
  ].entries()) {
    validateControlRow(row, 'research_task_controls', execTask, {
      schemaVersion: 1, task: execTask, reservation: resRef, coordinationResult: null,
      taskVersion: resBody.assignmentTaskVersion + index, status: row === p4.outcome.taskAfter ? 'running' : 'launching',
    }, 'retained task control');
  }
  for (const [row, planVersion, latestApproval] of [
    [ae.planAfter, 2, execApprovalRef], [re.planAfter, 3, re.newApprovalRef],
  ]) {
    same(latestApproval.plan, execPlanRef, 'retained plan approval');
    validateControlRow(row, 'research_plan_controls', execPlanRef, {
      schemaVersion: 1, plan: execPlanRef, planVersion, status: 'active', latestApproval, task: execTask, replaces: null,
    }, 'retained plan control');
  }
  const runOrigin = prefix.chain.startup.context.run;
  const runKey = {workspaceId: runOrigin.workspaceId, runId: runOrigin.runId};
  const originFields = [
    'workspaceId', 'runId', 'parentSessionId', 'runDefinitionDigest',
    'bootstrapConfigurationDigest', 'repositoryBindingDigest', 'sourceWorktreeBindingDigest',
  ];
  for (const row of [
    ae.runAfter, re.runAfter, p1.runAfter, p2.intent.runAfter, p2.outcome.runAfter, p3.runAfter,
    p4.intent.runAfter, p4.outcome.runAfter, ip.allocationFailureWhileActive.runAfter,
    ip.spawnUnknownWhileCancelled.runAfter, ip.spawnUnknownWhilePaused.runAfter, ip.lateReportAfterExecutionLaunch.runAfter,
  ]) {
    const {body} = row.value;
    same([row.table, row.key], ['research_run_controls', runKey], 'retained run control address');
    same(originFields.map(field => body[field]), originFields.map(field => runOrigin[field]), 'retained run identity');
    same(body.currentInput, proposal.researchBinding.input, 'retained run input');
    same(body.planReferences, [proposal.researchBinding.completedPlan, execPlanRef], 'retained run plans');
    same(body.currentPlan, row === ip.spawnUnknownWhileCancelled.runAfter ? null : execPlanRef, 'retained run current plan');
    same(body.parentRuntime, parentRef, 'retained run parent runtime');
  }

  const ca = p.catalogAlignment;
  assert.equal(ca.previousConditionalTotal, 63);
  assert.equal(ca.newConditionalTotal, 65);
  assert.equal(ca.researchObjectKinds, 9);
  assert.equal(ca.researchMetadataFamilies, 25);
  assert.equal(ca.sharedReportRegistry, 2);
  assert.equal(ca.formatVersion, 7);
  same(ca.poolAttribution, {
    childSourceRetainedBytes: [
      'research_execution_reservations', 'research_allocations', 'research_attachments',
      'research-execution-assignment-source', 'research_preparation_authorizations',
    ],
    childControlRetainedBytes: [
      'research_run_controls', 'research_plan_controls', 'research_task_controls',
      'research_launch_controls', 'research_session_states', 'research_runtime_attachments',
    ],
  }, 'retained catalog pool membership');

  const measuredRows = [
    ae.runAfter,
    ae.planAfter,
    re.runAfter,
    re.planAfter,
    p1.reservationRow,
    p1.taskAfter,
    p1.launchAfter,
    p1.runAfter,
    p2.intent.taskAfter,
    p2.intent.launchAfter,
    p2.intent.runAfter,
    p2.outcome.allocationRow,
    p2.outcome.taskAfter,
    p2.outcome.launchAfter,
    p2.outcome.runAfter,
    p3.attachmentRow,
    p3.assignmentObjectRow,
    p3.authorizationRow,
    p3.sessionAfter,
    p3.launchAfter,
    p3.taskAfter,
    p3.runAfter,
    p4.intent.launchAfter,
    p4.intent.taskAfter,
    p4.intent.runAfter,
    p4.outcome.runtimeRow,
    p4.outcome.sessionAfter,
    p4.outcome.launchAfter,
    p4.outcome.taskAfter,
    p4.outcome.runAfter,
    ol.normalEnd.sessionAfter,
    ol.normalEnd.launchAfter,
    ol.uiResume.runtimeRow,
    ol.uiResume.sessionAfter,
    ol.uiResume.launchAfter,
    ip.allocationFailureWhileActive.launchAfter,
    ip.allocationFailureWhileActive.runAfter,
    ip.spawnUnknownWhileCancelled.launchAfter,
    ip.spawnUnknownWhileCancelled.runAfter,
    ip.spawnUnknownWhilePaused.runAfter,
    ip.lateReportAfterExecutionLaunch.runAfter,
  ];
  const measurements = measuredRows.map(r => {
    validateExecutionLaunchWidths(r, jointBytes);
    return {table: r.table, key: r.key, ...measureExecutionLaunchRow(r)};
  });
  same(p.measurements, measurements, 'exact key plus committed occurrence projection');
  return measurements;
}

// Supplied-fact oracle helpers (do not authenticate credentials, native outcomes, or stores).
export function checkExecutionReservation(req, existingReservation, facts) {
  assert.equal(facts.parentBearer, 'supplied-current-parent', 'current parent bearer required');
  assert.equal(facts.grantState, 'active', 'matching active PlanExecutionGrant required');
  assert.equal(facts.grantMatchesPlan, true, 'grant must match exact execution plan/approval');

  if (existingReservation) {
    same(req.task, existingReservation.task, 'retry conflict: task mismatch');
    assert.equal(req.configuration.configurationId, existingReservation.configurationId, 'retry conflict: configId');
    assert.equal(req.configuration.configurationDigest, existingReservation.configurationDigest, 'retry conflict: configDigest');
    same(facts.grantApproval, existingReservation.approval, 'retry conflict: approval mismatch');
    same(facts.planResearchBinding, existingReservation.researchBinding, 'retry conflict: researchBinding mismatch');
    assert.equal(
      req.expectedTaskVersion,
      existingReservation.expectedTaskVersion,
      'retry conflict: expectedTaskVersion mismatch',
    );
    return {kind: 'idempotent-retry', reservation: existingReservation};
  }

  assert.equal(facts.runState, 'executing', 'run must be executing');
  assert.equal(facts.runVersion, req.expectedRunVersion, 'runVersion CAS');
  assert.equal(facts.taskVersion, req.expectedTaskVersion, 'taskVersion CAS');
  assert.equal(facts.blockersCount, 0, 'no retained blocker');
  assert.equal(facts.stageContinueRequired, false, 'stage continue gate cleared');
  assert.equal(facts.pendingClarification, null, 'no pending clarification');
  assert.equal(facts.priorResearchSettled, true, 'prior research reservations/allocations settled');
  same(facts.planResearchBinding, facts.currentSelectorBinding, 'stale researchBinding denies reservation');
  assert.equal(facts.profileQualification, 'supplied-verified-741', '#741 execution profile qualification required');
  assert(
    facts.derivedRunUsage + 1 <= facts.runMaxParallelChildren,
    'run-wide live-child capacity exceeded (including completed live research children)',
  );
  assert(facts.derivedPlanUsage + 1 <= facts.planMaxParallelChildren, 'plan-wide live-child capacity exceeded');
  return {kind: 'new-reservation', collectionsTouched: false, expectationsCreated: 0};
}

export function checkExecutionAllocation(group, existingGroups, facts) {
  assert(!existingGroups.includes(group.groupId), 'cross-plan or research worktree group reuse denied');
  assert.equal(facts.newlyCreatedPlanOwned, true, 'must allocate newly created plan-owned worktree');
  return 'allocated';
}

export function checkExecutionInterruptionPrecedence(runBefore, blocker) {
  if (runBefore.state === 'complete' || runBefore.state === 'cancelled') {
    return {state: runBefore.state, grantAction: 'keep-revoked', appendBlocker: false};
  }
  if (runBefore.state === 'paused') {
    return {
      state: 'paused',
      pauseReason: runBefore.pauseReason,
      resumeTarget: runBefore.resumeTarget,
      grantAction: 'keep-revoked',
      appendBlocker: true,
      blocker,
    };
  }
  return {
    state: 'blocked',
    pauseReason: null,
    resumeTarget: null,
    grantAction: 'pause-active-grant',
    appendBlocker: true,
    blocker,
  };
}

export function checkExecutionOrdinaryEnd(launchPhase) {
  if (launchPhase === 'interrupted') {
    return {launchPhase: 'interrupted', sessionState: 'terminal', capacityReleased: false};
  }
  assert.equal(launchPhase, 'running', 'normal ordinary end applies to running launch phase');
  return {launchPhase: 'ended', sessionState: 'terminal', capacityReleased: true};
}

export function checkExecutionResumeClassification(prestate) {
  if (prestate.stageContinueRequired) return {nextState: 'paused', pauseReason: 'stage_cancelled', grant: 'none'};
  if (prestate.hasBlocker || prestate.hasInterruptedAllocation) {
    return {nextState: 'blocked', pauseReason: null, resumeTarget: null, grant: 'none'};
  }
  if (prestate.pendingClarification) return {nextState: 'awaiting_clarification', grant: 'none'};
  if (!prestate.reserved) {
    return prestate.bindingCurrent
      ? {nextState: 'awaiting_resume_approval', resumeTarget: 'executing', grant: 'none'}
      : {nextState: 'assessing', resumeTarget: null, grant: 'none'};
  }
  if (prestate.launchPhase === 'running' || prestate.launchPhase === 'ended') {
    return {nextState: 'executing', pauseReason: null, resumeTarget: null, grant: 'none'};
  }
  const stageMap = {
    reserved: 'allocation',
    allocating: 'allocation',
    allocated: 'attachment',
    prepared: 'spawn',
    'spawn-pending': 'spawn',
  };
  assert(Object.hasOwn(stageMap, prestate.launchPhase), `unsupported pre-crash phase: ${prestate.launchPhase}`);
  return {nextState: 'blocked', interruptedAt: stageMap[prestate.launchPhase], grant: 'none'};
}
