import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { MODEL, PLANS, createProvider, digest, observePlanRead, stopOwnedChild } from './preflight.mjs';

const request = (provider, fields = {}, signal) => fetch(provider.url + '/chat/completions', {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ model: MODEL, messages: [], ...fields }),
  signal,
});
const readMessage = (content, toolCallId = 'plan-read') => ({
  role: 'tool', tool_call_id: toolCallId, content,
});

for (const [arm, revision, stream, toolName] of [
  ['sdk', 'A', false, 'read_selected_plan'],
  ['cli', 'B', true, 'view'],
]) {
  test(arm + ' stand-in receives an OpenAI-style tool call and returns exact plan bytes', { timeout: 5000 }, async t => {
    const provider = await createProvider({ arm, revision });
    t.after(provider.close);
    assert.equal(new URL(provider.url).hostname, '127.0.0.1');
    const listing = await (await fetch(provider.url + '/models')).json();
    assert.equal(listing.data[0].id, MODEL);

    const initialResponse = await request(provider, { stream });
    const initial = stream
      ? chunks(await initialResponse.text())[0].choices[0].delta
      : (await initialResponse.json()).choices[0].message;
    const call = initial.tool_calls[0];
    assert.equal(call.id, 'plan-read');
    assert.equal(call.function.name, toolName);
    assert.deepEqual(JSON.parse(call.function.arguments), arm === 'sdk' ? {} : { path: 'plan.md' });

    const completion = await request(provider, { stream, messages: [readMessage(PLANS[revision])] });
    assert.equal(completion.status, 200);
    const answer = stream
      ? chunks(await completion.text())[0].choices[0].delta.content
      : (await completion.json()).choices[0].message.content;
    assert.equal(typeof JSON.parse(answer).answer, 'string');
    assert.deepEqual(provider.receipt(), {
      requests: 2, planDigest: digest(PLANS[revision]), finalSent: true,
    });
  });
}

test('plan receipts require the exact bytes and one matching tool invocation', () => {
  assert.equal(observePlanRead([readMessage(PLANS.A)], PLANS.A), digest(PLANS.A));
  for (const messages of [
    [readMessage('plan.md')],
    [readMessage(PLANS.B)],
    [readMessage(PLANS.A, 'foreign')],
    [readMessage(PLANS.A), readMessage(PLANS.A)],
    [readMessage(PLANS.A.replaceAll('\n', '\r\n'))],
    [{ role: 'assistant', tool_call_id: 'plan-read', content: PLANS.A }],
  ]) {
    assert.equal(observePlanRead(messages, PLANS.A), null);
  }
});

test('the provider rejects unknown routes, wrong models, and a seventh completion request', { timeout: 5000 }, async t => {
  const provider = await createProvider({ arm: 'sdk', revision: 'A' });
  t.after(provider.close);
  const badRoute = await fetch(provider.url + '/unexpected');
  assert.equal(badRoute.status, 404);
  await badRoute.text();
  for (let i = 0; i < 6; i++) {
    const response = await request(provider, { model: 'other' });
    assert.equal(response.status, 400);
    await response.text();
  }
  const exhausted = await request(provider);
  assert.equal(exhausted.status, 429);
  await exhausted.text();
  assert.deepEqual(provider.receipt(), { requests: 6, planDigest: null, finalSent: false });
});

test('disconnect during a held response discards the later reply', { timeout: 5000 }, async t => {
  const provider = await createProvider({ arm: 'sdk', revision: 'A', holdFinal: true });
  t.after(provider.close);
  await (await request(provider)).json();

  const controller = new AbortController();
  const response = request(provider, { messages: [readMessage(PLANS.A)] }, controller.signal);
  const rejected = assert.rejects(response, { name: 'AbortError' });
  await provider.held;
  assert.equal(provider.receipt().finalSent, false);
  controller.abort();
  await rejected;
  await provider.disconnected;
  provider.release();
  assert.equal(provider.receipt().finalSent, false);
  assert.equal(provider.receipt().planDigest, digest(PLANS.A));
  const retry = await request(provider, { messages: [readMessage(PLANS.A)] });
  assert.equal(retry.status, 409);
  await retry.text();
  assert.equal(provider.receipt().finalSent, false);
});

test('targeted stop observes the owned substitute exit and leaves a second child alive', { timeout: 5000 }, async t => {
  const first = substitute(t);
  const second = substitute(t);
  await Promise.all([once(first.stdout, 'data'), once(second.stdout, 'data')]);

  const exit = await stopOwnedChild(first, 1500);
  assert.equal(exit.exited, true);
  assert.equal(first.exitCode === null && first.signalCode === null, false);
  assert.equal(second.exitCode, null);
  assert.equal(second.signalCode, null);
  assert.equal((await stopOwnedChild(second, 1500)).exited, true);
});

test('the packet records exact preflight source bytes and the retained plan digests', () => {
  const packet = JSON.parse(readFileSync(new URL('packet.json', import.meta.url), 'utf8'));
  for (const file of ['preflight.mjs', 'preflight.test.mjs']) {
    assert.equal(digest(readFileSync(new URL(file, import.meta.url))), packet.sourceSha256[file]);
  }
  for (const revision of ['A', 'B']) {
    assert.equal(digest(PLANS[revision]), packet.planSha256[revision]);
  }
});

function chunks(text) {
  const data = text.trim().split('\n\n');
  assert.equal(data.pop(), 'data: [DONE]');
  return data.map(row => JSON.parse(row.slice('data: '.length)));
}

function substitute(t) {
  const child = spawn(process.execPath, ['-e', "console.log('ready');setInterval(()=>{},1000)"], {
    shell: false, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'],
  });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      await stopOwnedChild(child, 1500);
    }
  });
  return child;
}
