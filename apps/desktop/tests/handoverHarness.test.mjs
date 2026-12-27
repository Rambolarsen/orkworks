import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  buildOrdinaryContinuationDraft,
  computeHandoverDigest,
  frameUntrustedContinuationHandover,
  ordinaryContinuationBlockReason,
  worktreeTransferSource,
} from '../src/ordinaryContinuation.ts';
import {
  normalizeManagedWorktreeCreation,
  submitManagedWorktreeSession,
} from '../electron/managedWorktree.ts';
import {
  prepareHandover,
  prepareManagedWorktreeHandover,
  verifyDelivery,
  verifyManagedWorktreeDelivery,
} from './fixtures/handoverHarness.mjs';

test('process doubles reject missing, duplicate and stale handovers before applying the fix', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'handover test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const source = prepareHandover(dir);
  const draft = buildOrdinaryContinuationDraft(source);
  const reviewed = draft.handoverText + '\nReviewed ✓';
  const lineage = {
    predecessorSessionId: source.id, lineageId: source.id, continuationIndex: 1,
    handoverDigest: await computeHandoverDigest(reviewed),
  };
  const options = {
    harnessId: 'claude-code', continuationLineage: lineage,
    initialPrompt: frameUntrustedContinuationHandover(reviewed, lineage),
  };
  const deliver = submissions => verifyDelivery(source, reviewed, submissions);
  assert.throws(() => deliver([]), /one submission/);
  assert.throws(() => deliver([options, options]), /one submission/);
  assert.throws(() => deliver([{ ...options, initialPrompt: draft.handoverText }]), /prompt mismatch/);
  assert.throws(() => deliver([{ ...options, continuationLineage: {
    ...lineage, handoverDigest: '0'.repeat(64),
  }}]), /lineage mismatch/);
  assert.throws(() => deliver([{ ...options, worktreeMode: 'new' }]), /ordinary workspace/);
  deliver([options]);
});

test('managed worktree handover routes through worktree transfer and repairs the linked worktree without touching parent', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'managed-handover test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const { workspace, source } = prepareManagedWorktreeHandover(dir);

  assert.match(ordinaryContinuationBlockReason(source) ?? '', /managed-worktree/i);
  const transferSource = worktreeTransferSource(source);
  assert.deepEqual(transferSource, {
    root: source.worktreeBinding.root,
    branch: 'feat/managed-handover',
    createdAt: source.created_at,
    token: 'live-close-token',
  });
  assert.equal(worktreeTransferSource({ ...source, atUsageLimit: false }), undefined);
  assert.equal(
    worktreeTransferSource({
      ...source,
      managedWorktree: { ...source.managedWorktree, cleanupStatus: 'retained_dirty' },
    }),
    undefined,
  );

  const draft = buildOrdinaryContinuationDraft(source);
  const reviewed = draft.handoverText + '\nReviewed ✓';
  const lineage = {
    predecessorSessionId: source.id,
    lineageId: source.id,
    continuationIndex: 1,
    handoverDigest: await computeHandoverDigest(reviewed),
  };
  const transfer = {
    workspace,
    root: transferSource.root,
    branch: transferSource.branch,
    closedToken: 'closed-transfer-token',
    backgroundJobsStopped: true,
  };
  const options = {
    harnessId: 'claude-code',
    expectedWorkspacePath: workspace,
    transfer,
    continuationLineage: lineage,
    initialPrompt: frameUntrustedContinuationHandover(reviewed, lineage),
  };
  const deliver = submissions =>
    verifyManagedWorktreeDelivery(
      workspace,
      source,
      reviewed,
      submissions,
      normalizeManagedWorktreeCreation,
      submitManagedWorktreeSession,
    );

  await assert.rejects(() => deliver([]), /one submission/);
  await assert.rejects(() => deliver([options, options]), /one submission/);
  await assert.rejects(
    () => deliver([{ ...options, transfer: { ...transfer, backgroundJobsStopped: false } }]),
    /Invalid worktree transfer/,
  );
  await assert.rejects(
    () => deliver([{ ...options, worktreeMode: 'new' }]),
    /Invalid worktree transfer/,
  );
  await assert.rejects(
    () => deliver([{ ...options, continuationLineage: { ...lineage, handoverDigest: '0'.repeat(64) } }]),
    /lineage mismatch/,
  );
  await deliver([options]);
});
