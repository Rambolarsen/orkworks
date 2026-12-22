import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { buildOrdinaryContinuationDraft, computeHandoverDigest, frameUntrustedContinuationHandover } from '../src/ordinaryContinuation.ts';
import { prepareHandover, verifyDelivery } from './fixtures/handoverHarness.mjs';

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
