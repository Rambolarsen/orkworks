import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { request } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { approvedPlans, matchesArtifactPin, startReviewPeer, verifyReviewEvidence } from './preflight.mjs';

const model = 'orkworks-claude-review-fixture';
const planDigest = '05ebdb23ff6c519db6a309b1f677217d640ba849a6d0a1de5ae3e3d49143f322';

function modelRequest(plan) {
  return { model, max_tokens: 32, stream: true,
    messages: [{ role: 'user', content: [{ type: 'text', text: plan }] }] };
}

function call(peer, { body = modelRequest(approvedPlans.A), path = '/v1/messages', key = 'fixture-only' } = {}) {
  return new Promise((resolve, reject) => {
    const req = request(new URL(path, peer.url), {
      method: 'POST', headers: { 'content-type': 'application/json', 'x-api-key': key },
    }, res => {
      const pieces = [];
      res.on('data', piece => pieces.push(piece));
      res.on('end', () => resolve({
        status: res.statusCode, id: res.headers['request-id'], body: Buffer.concat(pieces).toString(),
      }));
      res.on('error', reject);
    });
    req.on('error', reject);
    req.end(typeof body === 'string' ? body : JSON.stringify(body));
  });
}

test('a harmless child reaches the bound loopback peer and receives an Anthropic-style Agent tool stream', async t => {
  const peer = await startReviewPeer();
  t.after(() => peer.close());
  assert.equal(new URL(peer.url).hostname, '127.0.0.1');
  const client = spawn(process.execPath, ['--input-type=module', '-e', [
    "import { request } from 'node:http';",
    "const req = request(new URL('/v1/messages', process.argv[1]),",
    " {method:'POST', headers:{'x-api-key':'fixture-only'}},",
    " res => { res.pipe(process.stdout); process.exitCode = res.statusCode === 200 ? 0 : 1; });",
    "req.end(process.argv[2]);",
  ].join('\n'), peer.url, JSON.stringify(modelRequest(approvedPlans.A))], {
    env: process.platform === 'win32' ? { SystemRoot: process.env.SystemRoot } : {},
    stdio: ['ignore', 'pipe', 'inherit'], windowsHide: true,
  });
  t.after(() => { if (client.exitCode === null && client.signalCode === null) client.kill(); });
  const exited = once(client, 'close');
  const chunks = [];
  for await (const chunk of client.stdout) chunks.push(chunk);
  assert.deepEqual(await exited, [0, null]);
  const events = Buffer.concat(chunks).toString();
  assert.match(events, /event: message_start/);
  assert.match(events, /"name":"Agent"/);
  assert.match(events, /"stop_reason":"tool_use"/);
  assert.match(events, /event: message_stop/);
  const child = await call(peer);
  assert.match(child.body, /Synthetic review finding/);
  assert.deepEqual(peer.observations()[1], { id: child.id, planDigest, replyFinished: true });
});

test('the peer records no digest for changed or competing copies', async t => {
  const peer = await startReviewPeer();
  t.after(() => peer.close());
  await call(peer, { body: modelRequest(approvedPlans.B) });
  const competing = modelRequest(approvedPlans.A);
  competing.messages[0].content.push({ type: 'text', text: approvedPlans.A + 'Unapproved edit' });
  await call(peer, { body: competing });
  await call(peer, { body: modelRequest(approvedPlans.A) });
  assert.deepEqual(peer.observations().map(row => row.planDigest), [null, null, planDigest]);
});

test('the peer counts string and block user messages together', async t => {
  const peer = await startReviewPeer();
  t.after(() => peer.close());
  const competing = modelRequest(approvedPlans.A);
  competing.messages.push({ role: 'user', content: approvedPlans.B });
  await call(peer, { body: competing });
  const single = modelRequest(approvedPlans.A);
  single.messages[0].content = approvedPlans.A;
  await call(peer, { body: single });
  assert.deepEqual(peer.observations().map(row => row.planDigest), [null, planDigest]);
});

test('invalid routes, credentials, malformed or oversized requests cannot advance the script', async t => {
  const peer = await startReviewPeer();
  t.after(() => peer.close());
  assert.equal((await call(peer, { path: '/unexpected' })).status, 404);
  assert.equal((await call(peer, { key: 'invalid' })).status, 401);
  assert.equal((await call(peer, { body: '{' })).status, 400);
  assert.equal((await call(peer, { body: 'x'.repeat(256 * 1024 + 1) })).status, 413);
  assert.equal(peer.observations().length, 0);
  assert.match((await call(peer)).body, /"name":"Agent"/);
  for (let next = 0; next < 3; next++) await call(peer, { path: '/unexpected' });
  assert.equal((await call(peer)).status, 429);
});

test('cancel settles a held response and a later release cannot produce a report', async t => {
  const peer = await startReviewPeer({ behavior: 'hold' });
  t.after(() => peer.close());
  await call(peer);
  const pending = call(peer);
  const outcome = assert.rejects(pending, { code: 'ECONNRESET' });
  await peer.held;
  await peer.close();
  peer.release();
  await outcome;
  assert.equal(peer.observations().length, 2);
  assertUnavailableWithPeerRow(peer.observations()[1]);
});

test('a scripted disconnect cannot turn into a successful retry', async t => {
  const peer = await startReviewPeer({ behavior: 'disconnect' });
  t.after(() => peer.close());
  await call(peer);
  await assert.rejects(call(peer), { code: 'ECONNRESET' });
  assert.equal((await call(peer)).status, 409);
  assertUnavailableWithPeerRow(peer.observations()[1]);
});

test('the artifact pin rejects changed bytes and unsupported pins', async t => {
  const scratch = await mkdtemp(join(tmpdir(), 'orkworks-claude-pin-'));
  t.after(() => rm(scratch, { recursive: true, force: true }));
  const file = join(scratch, 'fixture');
  const sha256 = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';
  const sha512 = 'sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==';
  await writeFile(file, 'abc');
  assert.equal(await matchesArtifactPin(file, sha256), true);
  assert.equal(await matchesArtifactPin(file, sha512), true);
  assert.equal(await matchesArtifactPin(file, 'md5-invalid'), false);
  await writeFile(file, 'abd');
  assert.equal(await matchesArtifactPin(file, sha256), false);
  assert.equal(await matchesArtifactPin(file, sha512), false);
});

const expected = {
  attempt: 'approval-A', worktree: 'selected-worktree', session: 'owned-session',
  requestUuid: 'request-A', planDigest,
};
const complete = {
  live: {
    attempt: 'approval-A', worktree: 'selected-worktree', session: 'owned-session',
    requestUuids: ['request-A'], agentCall: 'tool-A', callSequence: 2, resultFor: 'tool-A', resultSequence: 4,
    child: 'child-A',
    output: 'output-A', outputDigest: 'a'.repeat(64), childRequest: 'response-A', outcome: 'success',
  },
  peer: [{ id: 'response-A', planDigest, replyFinished: true }],
  saved: [{
    worktree: 'selected-worktree', session: 'owned-session', agentCall: 'tool-A', child: 'child-A',
    output: 'output-A', outputDigest: 'a'.repeat(64),
  }],
  lifecycle: { attempt: 'approval-A', canceled: false, ownerExited: true, treeSettled: true },
};

function assertUnavailableWithPeerRow(row) {
  assert.equal(row.replyFinished, false);
  assert.equal(row.planDigest, planDigest);
  const evidence = structuredClone(complete);
  evidence.live.childRequest = row.id;
  evidence.peer = [row];
  assert.equal(verifyReviewEvidence(expected, evidence), 'unavailable');
}

test('the verifier accepts a complete synthetic join after independent lifecycle and saved-read checks', () => {
  assert.equal(verifyReviewEvidence(expected, complete), 'synthetic-complete');
});

const refusals = {
  'wrong approval echo': evidence => { evidence.live.requestUuids = ['request-B']; },
  'merged approval': evidence => { evidence.live.requestUuids.push('request-B'); },
  'missing approval echo': evidence => { evidence.live.requestUuids = []; },
  'report from another approval': evidence => { evidence.live.attempt = 'approval-B'; },
  'result for another tool': evidence => { evidence.live.resultFor = 'tool-B'; },
  'same tool result before its call': evidence => { evidence.live.resultSequence = 1; },
  'matching output in a linked worktree': evidence => { evidence.saved[0].worktree = 'linked-worktree'; },
  'competing saved children for one call': evidence => {
    evidence.saved.push({ ...evidence.saved[0], child: 'other-child' });
  },
  'duplicate peer request observation': evidence => { evidence.peer.push(evidence.peer[0]); },
  'nonmatching child bytes': evidence => { evidence.peer[0].planDigest = null; },
  'unobserved child request': evidence => { evidence.live.childRequest = 'response-B'; },
  'rewritten saved invocation after resume': evidence => { evidence.saved[0].agentCall = 'tool-B'; },
  'saved payload drift': evidence => { evidence.saved[0].outputDigest = 'b'.repeat(64); },
  'failed tool': evidence => { evidence.live.outcome = 'failed'; },
  'late result after cancellation': evidence => { evidence.lifecycle.canceled = true; },
  'stale cancellation or cleanup acknowledgement': evidence => { evidence.lifecycle.attempt = 'approval-B'; },
  'unsettled descendant': evidence => { evidence.lifecycle.treeSettled = false; },
  'live owner during purported saved read': evidence => { evidence.lifecycle.ownerExited = false; },
};
for (const [name, change] of Object.entries(refusals)) {
  test('the synthetic verifier refuses ' + name, () => {
    const evidence = structuredClone(complete);
    change(evidence);
    assert.equal(verifyReviewEvidence(expected, evidence), 'unavailable');
  });
}
