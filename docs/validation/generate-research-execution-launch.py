"""Offline research execution-launch-chain components: accepted #2340/#2344 shapes only; supplied facts never executed."""
import argparse
import base64
import copy
import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def canonical(x):
    return json.dumps(x, ensure_ascii=False, sort_keys=True, separators=(',', ':'))


def sha(x):
    return hashlib.sha256(x if isinstance(x, bytes) else x.encode('utf-8')).hexdigest()


def digest(name, x):
    return sha(name + '\n' + canonical(x))


def seal(obj, field, domain_name):
    obj[field] = digest(domain_name, obj)
    return obj


def origin(label, n=1):
    # Documentation labels only: no storage manifest or change hashing.
    return dict(
        storageEpoch='f' * 64,
        commitSequence=str(n),
        changeDigest=sha('UNQUALIFIED execution-launch label: ' + label),
    )


def pick(x, names):
    return {k: x[k] for k in names.split()}


def clone(x):
    return copy.deepcopy(x)


def native_path(text):
    return dict(encoding='unix-bytes', base64=base64.b64encode(text.encode('utf-8')).decode('ascii'))


def row(table, key, body, label, n=1):
    return dict(
        table=table,
        key=clone(key),
        value=dict(schemaVersion=1, body=clone(body), lastCommit=origin(label, n)),
    )


def measure(r):
    v = clone(r['value'])
    v.pop('lastCommit', None)
    if 'receipt' in v and isinstance(v['receipt'], dict):
        v['receipt'].pop('commit', None)
    size = lambda x: len(canonical(x).encode('utf-8'))
    return dict(
        chargeBytes=size(dict(key=r['key'], value=v)),
        wrapperBytes=size(dict(key=r['key'], value=r['value'])),
    )


def packet():
    prefix_raw = (ROOT / 'research-prefix-components.json').read_bytes()
    exec_raw = (ROOT / 'research-execution-components.json').read_bytes()
    prefix = json.loads(prefix_raw)
    exec_pkg = json.loads(exec_raw)

    chain = prefix['chain']
    run_ctx = chain['startup']['context']['run']
    run_key = pick(run_ctx, 'workspaceId runId')
    parent_row = prefix['runtimeHistory'][0]
    parent_ref = dict(**parent_row['key'], attachmentDigest=parent_row['value']['digest'])

    proposal = exec_pkg['proposal']['source']
    exec_plan_ref = exec_pkg['approval']['request']['plan']
    completed_research_plan = proposal['researchBinding']['completedPlan']
    research_binding = clone(proposal['researchBinding'])
    current_input = clone(research_binding['input'])
    exec_task = clone(exec_pkg['publicationEffects']['taskControl']['value']['body']['task'])
    exec_cfg_ref = clone(proposal['task']['configuration'])
    exec_group = clone(proposal['task']['group'])
    exec_approval_ref = clone(exec_pkg['approval']['planAfter']['value']['body']['latestApproval'])
    research_group = clone(chain['allocation']['group'])

    def run_body(version, state, **changes):
        b = dict(
            schemaVersion=1,
            profile='single-task-retained-file-research-execution-v1',
            **pick(
                run_ctx,
                'workspaceId runId parentSessionId runDefinitionDigest '
                'bootstrapConfigurationDigest repositoryBindingDigest sourceWorktreeBindingDigest',
            ),
            runVersion=version,
            state=state,
            currentInput=clone(current_input),
            planReferences=[clone(completed_research_plan), clone(exec_plan_ref)],
            currentPlan=clone(exec_plan_ref),
            pendingPlan=None,
            parentRuntime=clone(parent_ref),
            blockers=[],
            stageContinueRequired=False,
            pendingClarification=None,
            pauseReason=None,
            resumeTarget=None,
        )
        b.update(changes)
        return b

    # 0. Exact approval -> positive `executing` run state (R=51 -> R+1=52)
    approval_run_after = row(
        'research_run_controls',
        run_key,
        run_body(52, 'executing'),
        'execution-approval-executing',
        2,
    )
    approval_plan_after = row(
        'research_plan_controls',
        exec_plan_ref,
        dict(
            schemaVersion=1,
            plan=clone(exec_plan_ref),
            planVersion=2,
            status='active',
            latestApproval=clone(exec_approval_ref),
            task=clone(exec_task),
            replaces=None,
        ),
        'execution-approval-executing',
        2,
    )

    # Same-plan reapproval from awaiting_resume_approval while unreserved
    reapproval_ref = dict(
        plan=clone(exec_plan_ref),
        approvalId='execution-approval-2',
        approvalDigest=sha('UNQUALIFIED supplied reapproval body bytes'),
    )
    reapproval_run_before = run_body(
        52,
        'awaiting_resume_approval',
        pauseReason=None,
        resumeTarget='executing',
    )
    reapproval_run_after = row(
        'research_run_controls',
        run_key,
        run_body(53, 'executing', pauseReason=None, resumeTarget=None),
        'execution-reapproval-executing',
        3,
    )
    reapproval_plan_after = row(
        'research_plan_controls',
        exec_plan_ref,
        dict(
            schemaVersion=1,
            plan=clone(exec_plan_ref),
            planVersion=3,
            status='active',
            latestApproval=clone(reapproval_ref),
            task=clone(exec_task),
            replaces=None,
        ),
        'execution-reapproval-executing',
        3,
    )

    # 1. Phase 1 — Grant-gated execution reservation (runVersion 53, taskVersion 2, frozen 2)
    reservation_input = dict(
        task=clone(exec_task),
        configuration=clone(exec_cfg_ref),
        expectedRunVersion=52,
        expectedTaskVersion=1,
    )
    reservation_body = seal(
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            researchBinding=clone(research_binding),
            reservationId='execution-reservation-1',
            childSessionId='execution-child-1',
            configurationId=exec_cfg_ref['configurationId'],
            configurationDigest=exec_cfg_ref['configurationDigest'],
            approval=clone(exec_approval_ref),
            expectedTaskVersion=1,
            assignmentTaskVersion=2,
        ),
        'reservationDigest',
        'orkworks.research-execution-source-reservation.v1',
    )
    reservation_ref = dict(
        task=clone(exec_task),
        reservationId=reservation_body['reservationId'],
        reservationDigest=reservation_body['reservationDigest'],
    )
    reservation_row = row(
        'research_execution_reservations',
        exec_task,
        reservation_body,
        'phase1-reservation',
        3,
    )
    admission_frozen = dict(
        approval=clone(exec_approval_ref),
        parentRuntime=clone(parent_ref),
        expectedTaskVersion=1,
        assignmentTaskVersion=2,
    )
    phase1_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=2,
            status='launching',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase1-reservation',
        3,
    )
    phase1_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='reserved',
            allocation=None,
            attachmentId=None,
            spawnRuntime=None,
            observedDirectories=[],
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase1-reservation',
        3,
    )
    phase1_run = row(
        'research_run_controls',
        run_key,
        run_body(53, 'executing'),
        'phase1-reservation',
        3,
    )

    # 2a. Phase 2a — Allocation intent (runVersion 54, taskVersion 3, frozen 2)
    phase2a_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=3,
            status='launching',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase2a-allocation-intent',
        4,
    )
    phase2a_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='allocating',
            allocation=None,
            attachmentId=None,
            spawnRuntime=None,
            observedDirectories=[],
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase2a-allocation-intent',
        4,
    )
    phase2a_run = row(
        'research_run_controls',
        run_key,
        run_body(54, 'executing'),
        'phase2a-allocation-intent',
        4,
    )

    # 2b. Phase 2b — Proven plan-owned worktree allocation (runVersion 55, taskVersion 4, frozen 2)
    src_wt = chain['allocation']['allocatedWorktree']
    exec_worktree = seal(
        dict(
            repositoryBinding=clone(src_wt['repositoryBinding']),
            canonicalRoot=clone(exec_group['absolutePath']),
            rootObject=dict(src_wt['rootObject'], fileId='2901'),
            canonicalPrivateGitDirectory=native_path('/fixture/main/.git/worktrees/execution-group'),
            privateGitDirectoryObject=dict(src_wt['privateGitDirectoryObject'], fileId='2902'),
            kind='linked',
        ),
        'worktreeBindingDigest',
        'orkworks.worktree-binding.v1',
    )
    allocation_body = seal(
        dict(
            schemaVersion=1,
            reservation=clone(reservation_ref),
            allocationId='execution-allocation-1',
            group=clone(exec_group),
            allocatedWorktree=clone(exec_worktree),
        ),
        'allocationDigest',
        'orkworks.research-source-allocation.v1',
    )
    allocation_ref = dict(
        reservation=clone(reservation_ref),
        allocationId=allocation_body['allocationId'],
        allocationDigest=allocation_body['allocationDigest'],
    )
    allocation_row = row(
        'research_allocations',
        reservation_ref,
        allocation_body,
        'phase2b-allocation-outcome',
        5,
    )
    observed_dirs = [
        dict(
            kind='private-git',
            path=clone(exec_worktree['canonicalPrivateGitDirectory']),
            object=clone(exec_worktree['privateGitDirectoryObject']),
        ),
        dict(
            kind='root',
            path=clone(exec_worktree['canonicalRoot']),
            object=clone(exec_worktree['rootObject']),
        ),
    ]
    phase2b_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=4,
            status='launching',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase2b-allocation-outcome',
        5,
    )
    phase2b_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='allocated',
            allocation=clone(allocation_ref),
            attachmentId=None,
            spawnRuntime=None,
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase2b-allocation-outcome',
        5,
    )
    phase2b_run = row(
        'research_run_controls',
        run_key,
        run_body(55, 'executing'),
        'phase2b-allocation-outcome',
        5,
    )

    # 3. Phase 3 — Paired execution attachment & preparation authorization (runVersion 56, taskVersion 5, frozen 2)
    identity_p = dict(
        kind='child',
        workspaceId=exec_task['workspaceId'],
        runId=exec_task['runId'],
        planId=exec_task['planId'],
        planRevision=exec_task['planRevision'],
        taskId=exec_task['taskId'],
        taskVersion=2,  # Frozen assignmentTaskVersion, never live taskVersion 4/5
        reservationId=reservation_body['reservationId'],
        parentSessionId=run_ctx['parentSessionId'],
        childSessionId=reservation_body['childSessionId'],
        configurationId=exec_cfg_ref['configurationId'],
        configurationDigest=exec_cfg_ref['configurationDigest'],
    )
    attachment_body = seal(
        dict(
            schemaVersion=1,
            attachmentId='execution-attachment-1',
            reservation=clone(reservation_ref),
            allocation=clone(allocation_ref),
            assignmentIdentity=clone(identity_p),
        ),
        'attachmentDigest',
        'orkworks.research-source-attachment.v1',
    )
    attachment_row = row(
        'research_attachments',
        identity_p['childSessionId'],
        attachment_body,
        'phase3-execution-attach',
        6,
    )
    assignment_body = dict(
        schemaVersion=1,
        assignmentIdentity=clone(identity_p),
        plan=clone(exec_plan_ref),
        configuration=clone(exec_cfg_ref),
        researchBinding=clone(research_binding),
        approval=clone(exec_approval_ref),
        reservation=clone(reservation_ref),
        allocation=clone(allocation_ref),
        attachmentId=attachment_body['attachmentId'],
        criteria=clone(chain['assignment']['criteria']),
        rubric=clone(chain['assignment']['rubric']),
    )
    assignment_digest = digest('orkworks.research-execution-assignment-source.v1', assignment_body)
    assignment_object_key = dict(kind='research-execution-assignment-source', identity=clone(identity_p))
    assignment_object_row = dict(
        table='research_objects',
        key=clone(assignment_object_key),
        value=dict(
            schemaVersion=1,
            body=clone(assignment_body),
            digest=assignment_digest,
            lastCommit=origin('phase3-execution-attach', 6),
        ),
    )

    h_attach = origin('phase3-captured-H', 5)
    c_attach = origin('phase3-execution-attach', 6)
    ordinary_meta = dict(
        databaseEpoch='11111111-2222-4333-8444-555555555555',
        historyGeneration='1',
        createdAt='synthetic original execution child creation — not a timestamp proof',
    )
    auth_controls = dict(
        run=clone(phase2b_run),
        plan=clone(approval_plan_after),
        task=clone(phase2b_task),
        launch=clone(phase2b_launch),
    )
    auth_intent = dict(
        workspaceId=identity_p['workspaceId'],
        storageEpoch=h_attach['storageEpoch'],
        admissionEpoch='e' * 64,
        expectedCommit=clone(h_attach),
        ordinary=clone(ordinary_meta),
        assignmentIdentity=clone(identity_p),
        authority=dict(
            kind='original-parent-research-execution-source',
            parentRuntime=clone(parent_ref),
        ),
        attachment=dict(
            childSessionId=identity_p['childSessionId'],
            attachmentId=attachment_body['attachmentId'],
            attachmentDigest=attachment_body['attachmentDigest'],
        ),
        producerSource=dict(
            key=clone(assignment_object_key),
            digest=assignment_digest,
        ),
        controls=clone(auth_controls),
    )
    auth_body = dict(
        schemaVersion=1,
        permit=dict(sidecarGeneration=parent_ref['sidecarGeneration'], sequence='2'),
        intent=clone(auth_intent),
    )
    auth_digest = digest('orkworks.research-preparation-authorization.v1', auth_body)
    auth_row = dict(
        table='research_preparation_authorizations',
        key=clone(identity_p),
        value=dict(
            body=clone(auth_body),
            digest=auth_digest,
            lastCommit=clone(c_attach),
        ),
    )
    ordinary_member = dict(
        schemaVersion=1,
        assignmentIdentity=clone(identity_p),
        attachmentId=attachment_body['attachmentId'],
        assignmentSourceDigest=assignment_digest,
        preparationCommit=clone(c_attach),
    )
    ordinary_lineage = dict(createdAt=ordinary_meta['createdAt'], linkage=clone(ordinary_member))
    assignment_zero_ledgers = [
        dict(resource=name, used='0', reserved='0')
        for name in [
            'reporting-receipt-bytes',
            'assignment-record-bytes',
            'result-payload-bytes',
            'evaluation-artifact-bytes',
            'evaluation-artifact-read-bytes',
        ]
    ]
    phase3_session = row(
        'research_session_states',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            assignmentIdentity=clone(identity_p),
            attachmentId=attachment_body['attachmentId'],
            sessionId=identity_p['childSessionId'],
            producerRevision='1',
            state='prepared',
            runtime=None,
        ),
        'phase3-execution-attach',
        6,
    )
    phase3_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='prepared',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=None,
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase3-execution-attach',
        6,
    )
    phase3_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=5,
            status='launching',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase3-execution-attach',
        6,
    )
    phase3_run = row(
        'research_run_controls',
        run_key,
        run_body(56, 'executing'),
        'phase3-execution-attach',
        6,
    )

    # 4a. Phase 4a — Execution spawn intent (runVersion 57, taskVersion 6, frozen 2)
    spawn_runtime_initial = dict(
        sidecarGeneration=parent_ref['sidecarGeneration'],
        launchGeneration='e' * 64,
    )
    phase4a_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='spawn-pending',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=clone(spawn_runtime_initial),
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase4a-spawn-intent',
        7,
    )
    phase4a_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=6,
            status='launching',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase4a-spawn-intent',
        7,
    )
    phase4a_run = row(
        'research_run_controls',
        run_key,
        run_body(57, 'executing'),
        'phase4a-spawn-intent',
        7,
    )

    # 4b. Phase 4b — Proven spawn & running-bridge outcome (runVersion 58, taskVersion 7, frozen 2)
    child_runtime_body_1 = dict(
        schemaVersion=1,
        kind='child',
        assignmentIdentity=clone(identity_p),
        attachmentId=attachment_body['attachmentId'],
        sidecarGeneration=spawn_runtime_initial['sidecarGeneration'],
        launchGeneration=spawn_runtime_initial['launchGeneration'],
    )
    child_runtime_digest_1 = digest('orkworks.research-source-runtime-attachment.v1', child_runtime_body_1)
    child_runtime_key_1 = dict(
        kind='child',
        workspaceId=identity_p['workspaceId'],
        runId=identity_p['runId'],
        sessionId=identity_p['childSessionId'],
        sidecarGeneration=spawn_runtime_initial['sidecarGeneration'],
        launchGeneration=spawn_runtime_initial['launchGeneration'],
    )
    child_runtime_row_1 = dict(
        table='research_runtime_attachments',
        key=clone(child_runtime_key_1),
        value=dict(
            schemaVersion=1,
            body=clone(child_runtime_body_1),
            digest=child_runtime_digest_1,
            lastCommit=origin('phase4b-spawn-running', 8),
        ),
    )
    child_runtime_ref_1 = dict(**child_runtime_key_1, attachmentDigest=child_runtime_digest_1)
    phase4b_session = row(
        'research_session_states',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            assignmentIdentity=clone(identity_p),
            attachmentId=attachment_body['attachmentId'],
            sessionId=identity_p['childSessionId'],
            producerRevision='2',
            state='nonterminal',
            runtime=clone(child_runtime_ref_1),
        ),
        'phase4b-spawn-running',
        8,
    )
    phase4b_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='running',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=clone(spawn_runtime_initial),
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'phase4b-spawn-running',
        8,
    )
    phase4b_task = row(
        'research_task_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            taskVersion=7,
            status='running',
            reservation=clone(reservation_ref),
            coordinationResult=None,
        ),
        'phase4b-spawn-running',
        8,
    )
    phase4b_run = row(
        'research_run_controls',
        run_key,
        run_body(58, 'executing'),
        'phase4b-spawn-running',
        8,
    )

    # Ordinary child end (from running -> ended) and ordinary UI resume (new launchGeneration, frozen spawnRuntime)
    end_session = row(
        'research_session_states',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            assignmentIdentity=clone(identity_p),
            attachmentId=attachment_body['attachmentId'],
            sessionId=identity_p['childSessionId'],
            producerRevision='3',
            state='terminal',
            runtime=clone(child_runtime_ref_1),
        ),
        'ordinary-child-end',
        9,
    )
    end_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='ended',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=clone(spawn_runtime_initial),
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'ordinary-child-end',
        9,
    )

    child_runtime_body_2 = dict(
        schemaVersion=1,
        kind='child',
        assignmentIdentity=clone(identity_p),
        attachmentId=attachment_body['attachmentId'],
        sidecarGeneration=parent_ref['sidecarGeneration'],
        launchGeneration='1' * 64,
    )
    child_runtime_digest_2 = digest('orkworks.research-source-runtime-attachment.v1', child_runtime_body_2)
    child_runtime_key_2 = dict(
        kind='child',
        workspaceId=identity_p['workspaceId'],
        runId=identity_p['runId'],
        sessionId=identity_p['childSessionId'],
        sidecarGeneration=parent_ref['sidecarGeneration'],
        launchGeneration='1' * 64,
    )
    child_runtime_row_2 = dict(
        table='research_runtime_attachments',
        key=clone(child_runtime_key_2),
        value=dict(
            schemaVersion=1,
            body=clone(child_runtime_body_2),
            digest=child_runtime_digest_2,
            lastCommit=origin('ordinary-child-resume', 10),
        ),
    )
    child_runtime_ref_2 = dict(**child_runtime_key_2, attachmentDigest=child_runtime_digest_2)
    resumed_session = row(
        'research_session_states',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            assignmentIdentity=clone(identity_p),
            attachmentId=attachment_body['attachmentId'],
            sessionId=identity_p['childSessionId'],
            producerRevision='4',
            state='nonterminal',
            runtime=clone(child_runtime_ref_2),
        ),
        'ordinary-child-resume',
        10,
    )
    resumed_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='running',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=clone(spawn_runtime_initial),  # Frozen original spawnRuntime never overwritten
            observedDirectories=clone(observed_dirs),
            interruptedAt=None,
            reasonCode=None,
        ),
        'ordinary-child-resume',
        10,
    )

    # Interruption & terminal/pause precedence examples
    launch_blocker = dict(
        id='b-exec-launch-interrupted',
        kind='launch-interrupted',
        task=clone(exec_task),
        detail='Supplied native worktree allocation failure; capacity held conservatively.',
    )
    alloc_interrupted_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='interrupted',
            allocation=None,
            attachmentId=None,
            spawnRuntime=None,
            observedDirectories=[],
            interruptedAt='allocation',
            reasonCode='native-failure',
        ),
        'phase2b-allocation-interrupted',
        5,
    )
    alloc_interrupted_run = row(
        'research_run_controls',
        run_key,
        run_body(55, 'blocked', blockers=[clone(launch_blocker)]),
        'phase2b-allocation-interrupted',
        5,
    )
    spawn_unknown_launch = row(
        'research_launch_controls',
        exec_task,
        dict(
            schemaVersion=1,
            task=clone(exec_task),
            reservation=clone(reservation_ref),
            admission=clone(admission_frozen),
            phase='interrupted',
            allocation=clone(allocation_ref),
            attachmentId=attachment_body['attachmentId'],
            spawnRuntime=clone(spawn_runtime_initial),
            observedDirectories=clone(observed_dirs),
            interruptedAt='spawn',
            reasonCode='disposition-unknown',
        ),
        'phase4b-spawn-unknown',
        8,
    )
    spawn_unknown_cancelled_run = row(
        'research_run_controls',
        run_key,
        run_body(58, 'cancelled', currentPlan=None, blockers=[]),
        'phase4b-spawn-unknown-while-cancelled',
        8,
    )
    spawn_unknown_paused_run = row(
        'research_run_controls',
        run_key,
        run_body(
            58,
            'paused',
            blockers=[clone(launch_blocker)],
            pauseReason='parent_ended',
            resumeTarget='executing',
        ),
        'phase4b-spawn-unknown-while-paused',
        8,
    )
    late_report_blocker = dict(
        id='b-late-report-source-changed',
        kind='source-changed',
        task=None,
        detail='Supplied late research report correction after execution approval/launch.',
    )
    late_report_blocked_run = row(
        'research_run_controls',
        run_key,
        run_body(59, 'blocked', blockers=[clone(late_report_blocker)]),
        'late-report-source-changed',
        9,
    )

    measured_rows = [
        approval_run_after,
        approval_plan_after,
        reapproval_run_after,
        reapproval_plan_after,
        reservation_row,
        phase1_task,
        phase1_launch,
        phase1_run,
        phase2a_task,
        phase2a_launch,
        phase2a_run,
        allocation_row,
        phase2b_task,
        phase2b_launch,
        phase2b_run,
        attachment_row,
        assignment_object_row,
        auth_row,
        phase3_session,
        phase3_launch,
        phase3_task,
        phase3_run,
        phase4a_launch,
        phase4a_task,
        phase4a_run,
        child_runtime_row_1,
        phase4b_session,
        phase4b_launch,
        phase4b_task,
        phase4b_run,
        end_session,
        end_launch,
        child_runtime_row_2,
        resumed_session,
        resumed_launch,
        alloc_interrupted_launch,
        alloc_interrupted_run,
        spawn_unknown_launch,
        spawn_unknown_cancelled_run,
        spawn_unknown_paused_run,
        late_report_blocked_run,
    ]
    size = lambda x: len(canonical(x).encode('utf-8'))
    joint_parts_bytes = size(dict(authorization=auth_row['value'], ordinaryMember=ordinary_member))

    return dict(
        prefixSha256=sha(prefix_raw),
        executionProposalSha256=sha(exec_raw),
        assumptions=[
            'separate decoded examples, not a store or legal event history',
            'current Main/parent authority, epoch, owner, lease, health, rate and shown context supplied, never authenticated here',
            'PlanExecutionGrant and execution-child result reporting credentials are volatile server-held facts represented as label assertions only, never persisted or serialized',
            '#741 execution role/profile capability qualification, native worktree allocation, PTY spawn, paired H/G commit cutoffs, complete memberships, ledgers and actual effects remain supplied and unqualified',
        ],
        approvalExecuting=dict(
            runAfter=approval_run_after,
            planAfter=approval_plan_after,
            grantLabels=dict(
                grantState='active',
                grantSource='supplied-fresh-volatile',
                serialized=False,
            ),
            reapproval=dict(
                runBefore=reapproval_run_before,
                runAfter=reapproval_run_after,
                planAfter=reapproval_plan_after,
                newApprovalRef=reapproval_ref,
                expected='clear-resumeTarget-and-pauseReason/activate-plan/update-latestApproval',
            ),
        ),
        phase1Reservation=dict(
            logicalInput=reservation_input,
            domain='orkworks.research-execution-source-reservation.v1',
            reservationRow=reservation_row,
            taskAfter=phase1_task,
            launchAfter=phase1_launch,
            runAfter=phase1_run,
            collectionEffect=dict(
                collectionsTouched=False,
                expectationsCreated=0,
                researchReportCapabilityIssued=False,
            ),
            idempotentRetry=dict(
                submittedInput=clone(reservation_input),
                liveTaskVersionAtRetry=7,
                liveRunVersionAtRetry=58,
                returnedReservation=clone(reservation_body),
                expected='return-original-reservation-readonly-before-live-CAS',
            ),
            capacityBlockedByLiveResearchChild=dict(
                runMaxParallelChildren=1,
                planMaxParallelChildren=1,
                liveCompletedResearchChild=dict(
                    task=clone(chain['startup']['scope']['task']),
                    taskStatus='reported_complete',
                    sessionState='nonterminal',
                ),
                expected='deny-capacity-exceeded/never-terminate-live-research-child',
            ),
        ),
        phase2Allocation=dict(
            intent=dict(taskAfter=phase2a_task, launchAfter=phase2a_launch, runAfter=phase2a_run),
            outcome=dict(
                domain='orkworks.research-source-allocation.v1',
                worktreeDomain='orkworks.worktree-binding.v1',
                allocationRow=allocation_row,
                taskAfter=phase2b_task,
                launchAfter=phase2b_launch,
                runAfter=phase2b_run,
            ),
            crossPlanReuseDenial=dict(
                forbiddenResearchGroupId=research_group['groupId'],
                approvedExecutionGroupId=exec_group['groupId'],
                expected='deny-cross-plan-worktree-reuse',
            ),
        ),
        phase3AttachmentPreparation=dict(
            assignmentIdentity=identity_p,
            attachmentDomain='orkworks.research-source-attachment.v1',
            attachmentRow=attachment_row,
            assignmentDomain='orkworks.research-execution-assignment-source.v1',
            assignmentObjectRow=assignment_object_row,
            authorizationDomain='orkworks.research-preparation-authorization.v1',
            authorizationRow=auth_row,
            ordinaryMember=ordinary_member,
            ordinaryLineage=ordinary_lineage,
            dispatch=dict(
                commandKind='research-execution-source-attach',
                claim=None,
                authorityKind='original-parent-research-execution-source',
                producerSourceKind='research-execution-assignment-source',
                ordinarySchemaVersion=2,
            ),
            assignmentZeroLedgers=assignment_zero_ledgers,
            summaryStateInitial=dict(subjectRevision=1, status='Unassessed'),
            sessionAfter=phase3_session,
            launchAfter=phase3_launch,
            taskAfter=phase3_task,
            runAfter=phase3_run,
            ordinaryMemberBytes=size(ordinary_member),
            suppliedJointPartsBytes=joint_parts_bytes,
            ordinaryJointJobCeilingBytes=1048576,
        ),
        phase4SpawnRunning=dict(
            intent=dict(
                launchAfter=phase4a_launch,
                taskAfter=phase4a_task,
                runAfter=phase4a_run,
                runtimeAttachmentInserted=False,
            ),
            outcome=dict(
                runtimeDomain='orkworks.research-source-runtime-attachment.v1',
                runtimeRow=child_runtime_row_1,
                sessionAfter=phase4b_session,
                launchAfter=phase4b_launch,
                taskAfter=phase4b_task,
                runAfter=phase4b_run,
                startupDelivery=dict(
                    framing='ORKWORKS CHILD INSTRUCTIONS v1',
                    retainedResearchInputIncluded=False,
                    researchReportCapabilityIssued=False,
                    resultReportingCredential='supplied-volatile-separate-from-bearer',
                ),
            ),
        ),
        ordinaryLifecycle=dict(
            normalEnd=dict(
                sessionAfter=end_session,
                launchAfter=end_launch,
                capacityReleased=True,
                impliesReportedComplete=False,
            ),
            interruptedEnd=dict(
                launchPhaseBefore='interrupted',
                sessionStateAfter='terminal',
                launchPhaseAfter='interrupted',
                capacityReleased=False,
                requiredRecovery='observe-terminal',
            ),
            uiResume=dict(
                runtimeRow=child_runtime_row_2,
                sessionAfter=resumed_session,
                launchAfter=resumed_launch,
                frozenSpawnRuntimePreserved=True,
                restoresRevokedGrant=False,
            ),
        ),
        interruptionsAndPrecedence=dict(
            allocationFailureWhileActive=dict(
                launchAfter=alloc_interrupted_launch,
                runAfter=alloc_interrupted_run,
                grantPaused=True,
                capacityHeld=True,
            ),
            spawnUnknownWhileCancelled=dict(
                launchAfter=spawn_unknown_launch,
                runAfter=spawn_unknown_cancelled_run,
                absorbingTerminalPreserved=True,
                grantRemainsRevoked=True,
            ),
            spawnUnknownWhilePaused=dict(
                launchAfter=spawn_unknown_launch,
                runAfter=spawn_unknown_paused_run,
                pausePreserved=True,
                resumeTarget='executing',
            ),
            lateReportAfterExecutionLaunch=dict(
                runAfter=late_report_blocked_run,
                killsOrReconfiguresRunningChild=False,
            ),
            resumeInterruptedStageMap=dict(
                reserved='allocation',
                allocating='allocation',
                allocated='attachment',
                prepared='spawn',
                spawnPending='spawn',
            ),
        ),
        catalogAlignment=dict(
            previousConditionalTotal=63,
            newConditionalTotal=65,
            researchObjectKinds=9,
            researchMetadataFamilies=25,
            sharedReportRegistry=2,
            formatVersion=7,
            poolAttribution=dict(
                childSourceRetainedBytes=[
                    'research_execution_reservations',
                    'research_allocations',
                    'research_attachments',
                    'research-execution-assignment-source',
                    'research_preparation_authorizations',
                ],
                childControlRetainedBytes=[
                    'research_run_controls',
                    'research_plan_controls',
                    'research_task_controls',
                    'research_launch_controls',
                    'research_session_states',
                    'research_runtime_attachments',
                ],
            ),
        ),
        measurements=[dict(table=r['table'], key=r['key'], **measure(r)) for r in measured_rows],
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    wire = (json.dumps(packet(), ensure_ascii=False, indent=2) + '\n').encode('utf-8')
    if args.output:
        args.output.write_bytes(wire)
    else:
        sys.stdout.buffer.write(wire)
