import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { READINESS_CONCEPT_IDS } from '../electron/knowledgeReadiness.ts';
import { KnowledgeCache } from '../electron/knowledgeCache.ts';
import { verifyKnowledgeActivation } from '../electron/knowledgeProof.ts';

const resources = path.resolve(import.meta.dirname, '../resources/knowledge');
const starterPath = path.join(resources, 'starter.json');
const publicKey = readFileSync(path.join(resources, 'public-key.pem'), 'utf8');

test('packaged starter has eligible publisher-signed privacy and manifest proof', () => {
  const proof = verifyKnowledgeActivation(readFileSync(starterPath), publicKey);
  assert.equal(proof.bundle.privacyPolicyVersion, 1);
  assert.equal(proof.identity.version, 'brain-5');
  assert.equal(proof.identity.sequence, 5);
  assert.equal(proof.identity.bundleSha256, 'a48a1f2db312e1e27648eeaa528651687f365a2d90682b16df62c0631721dc77');
  const manifestBytes = Buffer.from(proof.activation.manifestEnvelopeBase64, 'base64');
  assert.equal(createHash('sha256').update(manifestBytes).digest('hex'),
    'b8d8faf7f9b5d7b2845c3af0226d085ae4fc540b3f43f53afa64f76b0a63d673');
  assert.equal(proof.bundle.pages.length, 36);
  assert.equal(proof.bundle.pages.filter(page => page.type === 'concept').length, 14);
  assert.ok(proof.bundle.capabilities.includes('taskmaster-assessment-v1'));
  assert.ok(proof.bundle.capabilities.includes('taskmaster-improvement-v1'));
  const entry = proof.bundle.pages.find(page => page.id === 'playbooks/taskmaster-improvement.md');
  assert.ok(entry, 'the signed improvement entry must be available offline');
  for (const concept of proof.bundle.readinessRubric?.concepts ?? []) {
    assert.ok(entry.relatedIds.includes(concept.pageId));
  }
  assert.equal(proof.identity.publicKeySha256, 'a35da5934c629903f8f31db5067a9c5086f8372c34e3d917c9efb7decfd465dd');
  assert.ok(proof.bundle.capabilities.includes('taskmaster-readiness-v1'));
  assert.deepEqual(proof.bundle.readinessRubric?.concepts.map(row => row.conceptId), [...READINESS_CONCEPT_IDS]);
  assert.ok(proof.bundle.readinessRubric?.concepts.every(row => row.levels.length === 5));
  assert.ok(proof.bundle.pages.some(page => page.id === 'playbooks/bounded-workflow-assessment.md'));
});

test('a fresh offline installation loads the signed packaged starter without a cache', async () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'orkworks-starter-'));
  try {
    const cache = new KnowledgeCache({ directory, publicKey, starterPath });
    const proof = await cache.load();
    assert.ok(proof, 'offline starter must establish independently verified knowledge');
    assert.ok(proof.bundle.capabilities.includes('taskmaster-readiness-v1'));
    assert.equal(proof.bundle.readinessRubric?.concepts.length, 14);
    assert.equal(proof.bundle.privacyPolicyVersion, 1);
    assert.equal(proof.identity.publicKeySha256, 'a35da5934c629903f8f31db5067a9c5086f8372c34e3d917c9efb7decfd465dd');
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
