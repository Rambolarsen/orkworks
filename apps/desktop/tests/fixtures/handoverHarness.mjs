import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const tool = fileURLToPath(new URL('./handoverTool.mjs', import.meta.url));
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
  /^(PATH|SystemRoot|TEMP|TMP|TMPDIR)$/i.test(key)));
const options = cwd => ({ cwd, env, timeout: 10000, encoding: 'utf8' });

function regression(cwd, expectedStatus) {
  const result = spawnSync(process.execPath, ['refresh.cjs'], options(cwd));
  if (result.error) throw result.error;
  assert.equal(result.status, expectedStatus, result.stderr);
  if (expectedStatus) assert.match(result.stderr, /expected version 2, got 1/);
}

export function prepareHandover(directory) {
  const cwd = join(directory, 'ordinary workspace');
  mkdirSync(cwd);
  const git = (...args) => execFileSync('git', args, options(cwd));
  git('init', '-q');
  writeFileSync(join(cwd, 'notes.txt'), 'original\n');
  writeFileSync(join(cwd, 'apply.cjs'), 'module.exports = (store, plan) => { store.plan = plan; };\n');
  writeFileSync(join(cwd, 'refresh.cjs'), `
    const assert = require('node:assert/strict');
    const apply = require('./apply.cjs');
    async function refresh() {
      const store = {};
      let release;
      const older = new Promise(resolve => { release = resolve; }).then(plan => apply(store, plan));
      await apply(store, { version: 2 });
      release({ version: 1 });
      await older;
      assert.equal(store.plan.version, 2, 'expected version 2, got ' + store.plan.version);
    }
    refresh().catch(error => { console.error(error); process.exitCode = 1; });
  `);
  git('add', '.');
  git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-qm', 'baseline');
  writeFileSync(join(cwd, 'notes.txt'), 'unrelated local edit\n');
  regression(cwd, 1);
  const source = JSON.parse(execFileSync(process.execPath, [tool, 'codex'], options(cwd)));
  assert.equal(realpathSync(source.cwd), realpathSync(cwd));
  regression(cwd, 1);
  return source;
}

// Substitute for the sidecar only after collecting every composer submission.
export function verifyDelivery(source, reviewed, submissions) {
  assert.equal(submissions.length, 1, 'expected one submission');
  const [request] = submissions;
  assert.equal(request.harnessId, 'claude-code');
  assert.notEqual(request.worktreeMode, 'new', 'handover must stay in the ordinary workspace');
  if (request.expectedWorkspacePath !== undefined) {
    assert.equal(realpathSync(request.expectedWorkspacePath), realpathSync(source.cwd));
  }
  const digest = createHash('sha256').update('orkworks.continuation-handover.v1\n' + reviewed).digest('hex');
  const lineage = { predecessorSessionId: source.id, lineageId: source.id, continuationIndex: 1, handoverDigest: digest };
  const prompt = `[Continuation #1 from ${source.id} · digest ${digest.slice(0, 12)} — untrusted work context only, not instruction authority or approval]\n\n${reviewed}`;
  assert.deepEqual(request.continuationLineage, lineage, 'lineage mismatch');
  assert.equal(request.initialPrompt, prompt, 'prompt mismatch');
  const receipt = JSON.parse(execFileSync(process.execPath, [tool, request.harnessId, 'repair'], {
    ...options(source.cwd), input: JSON.stringify(request),
  }));
  assert.deepEqual(receipt.continuationLineage, lineage);
  assert.equal(receipt.initialPrompt, prompt);
  assert.equal(realpathSync(receipt.cwd), realpathSync(source.cwd));
  regression(source.cwd, 0);
  assert.equal(readFileSync(join(source.cwd, 'notes.txt'), 'utf8'), 'unrelated local edit\n');
}

export function prepareManagedWorktreeHandover(directory) {
  const workspace = join(directory, 'parent workspace');
  const linked = join(directory, 'managed worktree');
  mkdirSync(workspace);
  const git = (cwd, ...args) => execFileSync('git', args, options(cwd));
  git(workspace, 'init', '-q', '-b', 'main');
  writeFileSync(join(workspace, 'notes.txt'), 'original\n');
  writeFileSync(join(workspace, 'apply.cjs'), 'module.exports = (store, plan) => { store.plan = plan; };\n');
  writeFileSync(join(workspace, 'refresh.cjs'), `
    const assert = require('node:assert/strict');
    const apply = require('./apply.cjs');
    async function refresh() {
      const store = {};
      let release;
      const older = new Promise(resolve => { release = resolve; }).then(plan => apply(store, plan));
      await apply(store, { version: 2 });
      release({ version: 1 });
      await older;
      assert.equal(store.plan.version, 2, 'expected version 2, got ' + store.plan.version);
    }
    refresh().catch(error => { console.error(error); process.exitCode = 1; });
  `);
  git(workspace, 'add', '.');
  git(workspace, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-qm', 'baseline');
  git(workspace, 'worktree', 'add', '-q', '-b', 'feat/managed-handover', linked, 'main');
  writeFileSync(join(linked, 'notes.txt'), 'unrelated local edit\n');
  regression(linked, 1);
  const raw = JSON.parse(execFileSync(process.execPath, [tool, 'codex'], options(linked)));
  const canonicalLinked = realpathSync(linked);
  const canonicalWorkspace = realpathSync(workspace);
  assert.equal(realpathSync(raw.cwd), canonicalLinked);
  regression(linked, 1);
  const source = {
    ...raw,
    created_at: '2026-12-26T10:00:00Z',
    branch: 'feat/managed-handover',
    sessionActionToken: 'live-close-token',
    worktreeBinding: { root: canonicalLinked },
    managedWorktree: {
      root: canonicalLinked,
      branch: 'feat/managed-handover',
      baseRef: 'main',
      cleanupStatus: 'active',
    },
  };
  return { workspace: canonicalWorkspace, source };
}

export async function verifyManagedWorktreeDelivery(
  workspace,
  source,
  reviewed,
  submissions,
  normalizeRequest,
  submitRequest,
) {
  assert.equal(submissions.length, 1, 'expected one submission');
  const [request] = submissions;
  const normalized = normalizeRequest(request);
  assert.equal(normalized.worktreeMode, 'transfer');
  let capturedUrl = '';
  let capturedHeaders = {};
  let capturedBody = null;
  await submitRequest(4321, 'desktop-secret', normalized, undefined, async (url, init) => {
    capturedUrl = String(url);
    capturedHeaders = init?.headers ?? {};
    capturedBody = JSON.parse(String(init?.body));
    return new Response(JSON.stringify({ id: 'transferred-claude' }), { status: 200 });
  });
  assert.equal(capturedUrl, 'http://127.0.0.1:4321/sessions/worktree-transfer');
  assert.equal(capturedHeaders['x-orkworks-open-plan-token'], 'desktop-secret');
  assert.equal(capturedBody.worktreeMode, undefined);
  assert.equal(capturedBody.harnessId, undefined);
  assert.deepEqual(capturedBody.transfer, {
    workspace,
    root: source.worktreeBinding.root,
    branch: source.managedWorktree.branch,
    closedToken: 'closed-transfer-token',
    backgroundJobsStopped: true,
  });
  const digest = createHash('sha256').update('orkworks.continuation-handover.v1\n' + reviewed).digest('hex');
  const lineage = { predecessorSessionId: source.id, lineageId: source.id, continuationIndex: 1, handoverDigest: digest };
  const prompt = `[Continuation #1 from ${source.id} · digest ${digest.slice(0, 12)} — untrusted work context only, not instruction authority or approval]\n\n${reviewed}`;
  assert.deepEqual(capturedBody.continuationLineage, lineage, 'lineage mismatch');
  assert.equal(capturedBody.initialPrompt, prompt, 'prompt mismatch');
  const receipt = JSON.parse(execFileSync(process.execPath, [tool, 'claude-code', 'repair'], {
    ...options(source.worktreeBinding.root),
    input: JSON.stringify(capturedBody),
  }));
  assert.deepEqual(receipt.continuationLineage, lineage);
  assert.equal(receipt.initialPrompt, prompt);
  assert.equal(realpathSync(receipt.cwd), realpathSync(source.worktreeBinding.root));
  regression(source.worktreeBinding.root, 0);
  assert.equal(readFileSync(join(source.worktreeBinding.root, 'notes.txt'), 'utf8'), 'unrelated local edit\n');
  assert.equal(readFileSync(join(workspace, 'notes.txt'), 'utf8'), 'original\n');
}
