import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import test from 'node:test';
import { model, planDigests, plans, readReceipt, startPeer } from './copilot-plan-review-loopback.mjs';

const review = { answer: 'Restore the snapshot.', findings: [] };

function send(peer, fields = {}) {
  return fetch(peer.url, {
    method: 'POST', body: JSON.stringify({ model, messages: [{ role: 'user', content: 'Review rollback.' }], ...fields }),
  });
}

test('Chat Completions requests the selected read and observes only exact tool bytes', { timeout: 5000 }, async t => {
  const peer = await startPeer({ plan: 'B' });
  t.after(() => peer.close());
  const first = await (await send(peer)).json();
  const call = first.choices[0].message.tool_calls[0];
  assert.equal(call.function.name, 'read_selected_plan');
  const messages = [
    first.choices[0].message,
    { role: 'tool', tool_call_id: call.id, content: plans.B },
  ];
  assert.equal((await send(peer, { messages: [{ ...messages[1], content: plans.A }] })).status, 422);
  assert.equal(peer.observation().deliveredPlan, null);

  const response = await send(peer, { messages, stream: true });
  assert.match(response.headers.get('content-type'), /^text\/event-stream/);
  const frames = (await response.text()).trim().split('\n\n').map(frame => frame.slice(6));
  assert.equal(frames.pop(), '[DONE]');
  assert.equal(JSON.parse(frames.at(-1)).choices[0].finish_reason, 'stop');
  const reply = JSON.parse(frames.map(frame => JSON.parse(frame).choices[0].delta.content ?? '').join(''));
  const receipt = readReceipt({ attempt: 'completed-b', ...peer.observation(), canceled: false, exited: false, reply },
    { attempt: 'completed-b', plan: 'B' });
  assert.equal(receipt.deliveredPlan, planDigests.B);
  assert.equal(receipt.outcome, 'answered');
  assert.deepEqual(receipt.reply, review);
});

test('peer refuses wrong model, oversized body, and a seventh request', { timeout: 5000 }, async t => {
  const peer = await startPeer({ plan: 'A' });
  t.after(() => peer.close());
  assert.equal((await send(peer, { model: 'wrong' })).status, 422);
  assert.equal((await send(peer, { messages: [{ content: 'x'.repeat(66_000) }] })).status, 413);
  assert.equal((await send(peer)).status, 200);
  for (let index = 0; index < 4; index++) {
    assert.equal((await send(peer, { messages: [] })).status, index === 3 ? 429 : 422);
  }
  assert.equal(peer.observation().requests, 6);
});

test('cancellation records a held request and a real owned child exit separately', { timeout: 5000 }, async t => {
  const peer = await startPeer({ plan: 'A', hold: true });
  t.after(() => peer.close());
  const entered = once(peer.events, 'held');
  const code = 'fetch(process.argv[1], { method: "POST", body: process.argv[2] }).then(r => r.text()).catch(() => {});';
  const child = spawn(process.execPath, ['-e', code, peer.url, JSON.stringify({ model, messages: [{}] })], { env: {} });
  const exited = once(child, 'exit');
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await exited;
  });
  await Promise.race([entered, exited.then(() => { throw new Error('Child exited before the request was held'); })]);
  assert.equal(child.exitCode, null);
  assert.equal(peer.observation().held, true);
  assert.equal(child.kill(), true);
  const [exitCode, signal] = await exited;
  assert.ok(signal || exitCode !== null);
  peer.release();
  const receipt = readReceipt({ attempt: 'cancel-a', ...peer.observation(), canceled: true, exited: true, reply: null }, { attempt: 'cancel-a', plan: 'A' });
  assert.equal(receipt.outcome, 'canceled');
  assert.equal(receipt.exited, true);
});

test('peer closes a held connection at its case deadline', { timeout: 5000 }, async t => {
  const peer = await startPeer({ plan: 'A', hold: true, timeoutMs: 1000 });
  t.after(() => peer.close());
  const entered = once(peer.events, 'held');
  const stopped = assert.rejects(send(peer), TypeError);
  await Promise.race([entered, stopped.then(() => { throw new Error('Peer closed before holding the request'); })]);
  await stopped;
  assert.equal(peer.observation().held, true);
  await peer.close();
  await assert.rejects(send(peer), TypeError);
});

test('receipt attribution rejects late replies and validates provenance and findings', () => {
  const receipt = { attempt: 'review-b', requests: 2, deliveredPlan: planDigests.B, held: false, canceled: false,
    exited: true, reply: { answer: 'Review.', findings: [{ severity: 'high', line: 500 }] } };
  const expected = { attempt: 'review-b', plan: 'B' };
  assert.deepEqual(readReceipt(receipt, expected).reply.findings, [{ severity: 'high', line: null }]);
  assert.throws(() => readReceipt(receipt, { ...expected, attempt: 'review-a' }), /attempt/);
  assert.throws(() => readReceipt({ ...receipt, requests: 7 }, expected), /requests/);
  assert.throws(() => readReceipt({ ...receipt, requests: 1 }, expected), /observations/);
  assert.throws(() => readReceipt({ ...receipt, requests: 0, deliveredPlan: null, held: true }, expected), /observations/);
  assert.throws(() => readReceipt({ ...receipt, deliveredPlan: 'unrelated' }, expected), /digest/);
  assert.throws(() => readReceipt({ ...receipt, deliveredPlan: planDigests.A }, expected), /digest/);
  assert.throws(() => readReceipt({ ...receipt, reply: { answer: false } }, expected), /reply/);
  assert.equal(readReceipt({ ...receipt, canceled: true }, expected).reply, null);
  assert.equal(readReceipt({ ...receipt, deliveredPlan: null }, expected).reply.findings[0].line, null);
});
