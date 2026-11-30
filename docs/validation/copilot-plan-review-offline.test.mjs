// Offline qualification only. The SDK connects to a scripted loopback peer.
import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import { EventEmitter, once } from 'node:events';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { resolve } from 'node:path';
import test from 'node:test';

const sdkRoot = process.env.ORKWORKS_COPILOT_FIXTURE_PACKAGE;
assert.ok(sdkRoot, 'Set ORKWORKS_COPILOT_FIXTURE_PACKAGE to the disposable pnpm project');
const manifest = JSON.parse(readFileSync(resolve(sdkRoot, 'node_modules/@microsoft/copilot-sdk/package.json'), 'utf8'));
assert.equal(manifest.version, '2.0.4', 'The scripted peer targets this exact SDK version');
const loadSdk = createRequire(resolve(sdkRoot, 'package.json'));
const { CopilotClient, RuntimeConnection } = loadSdk('@microsoft/copilot-sdk');
const { createMessageConnection, StreamMessageReader, StreamMessageWriter } =
  createRequire(loadSdk.resolve('@microsoft/copilot-sdk'))('vscode-jsonrpc/node');

const planA = '# Migration\nWrite in the new format.\n';
const planB = planA + '## Rollback\nThe release owner restores the snapshot on the first failed read.\n';
const question = 'Can we roll back after the first write?';
const answerA = { answer: 'The plan gives no rollback trigger.', findings: [{ severity: 'high', line: 2 }] };
const answerB = { answer: 'The release owner restores the snapshot.', findings: [] };
const digest = text => createHash('sha256').update(text, 'utf8').digest('hex');
const schema = {
  type: 'object', additionalProperties: false, required: ['answer', 'findings'],
  properties: {
    answer: { type: 'string' },
    findings: {
      type: 'array',
      items: {
        type: 'object', additionalProperties: false, required: ['severity', 'line'],
        properties: { severity: { enum: ['low', 'medium', 'high'] }, line: { type: ['integer', 'null'] } },
      },
    },
  },
};

for (const [label, plan, expected] of [['A', planA, answerA], ['B', planB, answerB]]) {
  test('SDK delivers only pinned plan ' + label + ' and correlates the root reply', { timeout: 6000 }, async t => {
    const { session, take, notify } = await makeFixture(t, plan);
    const response = session.sendAndWait({ prompt: question, responseSchema: schema }, 3000);
    const send = await take('session.send');
    assert.equal(send.prompt, question);
    assert.deepEqual(send.responseFormat.jsonSchema.schema, schema);

    notify('external_tool.requested', {
      requestId: 'read-' + label, toolName: 'read_selected_plan', toolCallId: 'tool-' + label, arguments: {},
    });
    const read = await take('session.tools.handlePendingToolCall');
    assert.equal(read.requestId, 'read-' + label);
    assert.equal(read.result, plan);
    const receivedDigest = digest(read.result);
    assert.equal(receivedDigest, digest(plan));
    assert.notEqual(receivedDigest, digest(plan === planA ? planB : planA));

    notify('assistant.message', { originatingMessageId: 'foreign', content: 'foreign' });
    notify('assistant.message', { originatingMessageId: 'review', content: 'worker' }, { agentId: 'child' });
    notify('assistant.message', { originatingMessageId: 'review', content: JSON.stringify(expected) });
    notify('assistant.message', { originatingMessageId: 'foreign', content: 'late foreign' });
    notify('session.idle', {});
    const reply = await response;
    assert.deepEqual(decodeReview(reply.data.content, read.result), expected);
    const currentPlan = plan === planA ? planB : planA;
    assert.notEqual(receivedDigest, digest(currentPlan), 'display against earlier bytes after a plan change');
  });
}

test('SDK callback rejects path arguments and sends explicit read, write, and shell denials', { timeout: 6000 }, async t => {
  const { connectionOptions, take, notify } = await makeFixture(t, planA);
  assert.deepEqual(connectionOptions.tools.availableTools, ['read_selected_plan']);
  notify('external_tool.requested', {
    requestId: 'wrong-args', toolName: 'read_selected_plan', toolCallId: 'tool-args',
    arguments: { path: 'unrelated.md' },
  });
  const bad = await take('session.tools.handlePendingToolCall');
  assert.equal(bad.result, undefined);
  assert.match(bad.error, /pathless/);

  for (const kind of ['read', 'write', 'shell']) {
    notify('permission.requested', { requestId: kind, permissionRequest: { kind } });
    const permission = await take('session.permissions.handlePendingPermissionRequest');
    assert.equal(permission.requestId, kind);
    assert.equal(permission.result.kind, 'denied-no-approval-rule-and-could-not-request-from-user');
  }
});

test('SDK timeout leaves abort explicit and a late canceled answer cannot become current', { timeout: 6000 }, async t => {
  const { session, take, notify, requests } = await makeFixture(t, planA);
  const pending = session.sendAndWait({ prompt: question, responseSchema: schema }, 300);
  const expiration = assert.rejects(pending, /Timeout/);
  await take('session.send');
  await expiration;
  assert.equal(requests.includes('session.abort'), false);

  await session.abort();
  const abort = await take('session.abort');
  assert.equal(abort.sessionId, session.sessionId);
  const settled = onceEvent(session, 'session.idle');
  notify('session.idle', { aborted: true });
  assert.equal((await settled).data.aborted, true);

  const late = onceEvent(session, 'assistant.message');
  notify('assistant.message', { originatingMessageId: 'review', content: JSON.stringify(answerA) });
  assert.equal((await late).data.originatingMessageId, 'review');
  await assert.rejects(pending, /Timeout/);
});

test('an acknowledged abort and aborted idle reject an active structured wait', { timeout: 6000 }, async t => {
  const { session, take, notify } = await makeFixture(t, planA);
  const pending = session.sendAndWait({ prompt: question, responseSchema: schema }, 3000);
  const canceled = assert.rejects(pending, /aborted/);
  await take('session.send');
  await notify('user.message', { messageId: 'review' });
  await session.abort();
  assert.equal((await take('session.abort')).sessionId, session.sessionId);
  await notify('session.idle', { aborted: true });
  await canceled;
});

test('a path-only CLI JSONL replay preserves unknown input provenance', () => {
  const jsonl = [
    { type: 'tool.execution_start', data: { toolName: 'view', arguments: { path: 'plan.md' } } },
    { type: 'assistant.message', data: { content: JSON.stringify(answerA) } },
  ].map(event => JSON.stringify(event)).join('\n');
  assert.deepEqual(replayCli(jsonl), { path: 'plan.md', artifactDigest: null, result: { ...answerA, findings: [{ severity: 'high', line: null }] } });
});

test('malformed results are rejected and unverified plan links are removed', () => {
  assert.throws(() => decodeReview('bad JSON', planA), SyntaxError);
  assert.throws(() => decodeReview('{"answer":17,"findings":[]}', planA), /review/);
  const result = { answer: 'Investigate rollback.', findings: [{ severity: 'high', line: 100 }] };
  assert.deepEqual(decodeReview(JSON.stringify(result), planA), {
    answer: result.answer, findings: [{ severity: 'high', line: null }],
  });
});

function onceEvent(session, type) {
  return new Promise(resolveEvent => {
    const unsubscribe = session.on(type, event => {
      unsubscribe();
      resolveEvent(event);
    });
  });
}

async function makeFixture(t, plan) {
  const arrivals = new EventEmitter();
  const queue = [];
  const requests = [];
  let rpc;
  let socket;
  let client;
  const server = createServer(accepted => {
    socket = accepted;
    rpc = createMessageConnection(new StreamMessageReader(accepted), new StreamMessageWriter(accepted));
    const handlers = {
      connect: () => ({ protocolVersion: 4 }),
      'session.create': params => ({ sessionId: params.sessionId }),
      'session.send': () => ({ messageId: 'review' }),
      'session.abort': () => ({}),
      'session.tools.handlePendingToolCall': () => ({ handled: true }),
      'session.permissions.handlePendingPermissionRequest': () => ({ handled: true }),
    };
    for (const [method, handler] of Object.entries(handlers)) {
      rpc.onRequest(method, params => {
        requests.push(method);
        queue.push({ method, params });
        arrivals.emit(method);
        return handler(params);
      });
    }
    rpc.listen();
  });
  t.after(async () => {
    await client?.forceStop();
    rpc?.dispose();
    socket?.destroy();
    await new Promise(done => server.close(done));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');

  async function take(method) {
    let index = queue.findIndex(request => request.method === method);
    while (index === -1) {
      await once(arrivals, method, { signal: AbortSignal.timeout(1500) });
      index = queue.findIndex(request => request.method === method);
    }
    return queue.splice(index, 1)[0].params;
  }

  client = new CopilotClient({
    mode: 'coding-agent',
    runtime: RuntimeConnection.forTcp('127.0.0.1', server.address().port),
  });
  const session = await client.createSession({
    tools: {
      availableTools: ['read_selected_plan'],
      definitions: [{
        name: 'read_selected_plan',
        description: 'Read the plan selected for this offline review',
        parameters: { type: 'object', properties: {}, additionalProperties: false },
        handler(args) {
          if (!args || typeof args !== 'object' || Array.isArray(args) || Object.keys(args).length) {
            throw new Error('Selected-plan read is pathless');
          }
          return plan;
        },
      }],
    },
    permissions: { onRequest: () => ({ kind: 'denied-no-approval-rule-and-could-not-request-from-user' }) },
  });
  const connectionOptions = await take('session.create');

  function notify(type, data, extra = {}) {
    return rpc.sendNotification('session.event', {
      sessionId: session.sessionId,
      event: { id: randomUUID(), type, timestamp: new Date().toISOString(), data, ...extra },
    });
  }

  return { session, connectionOptions, take, notify, requests };
}

function decodeReview(text, plan) {
  const result = JSON.parse(text);
  if (!result || typeof result.answer !== 'string' || !Array.isArray(result.findings)) {
    throw new Error('Malformed review result');
  }
  const lastLine = plan?.trimEnd().split('\n').length ?? 0;
  const findings = result.findings.map(finding => {
    if (!finding || !['low', 'medium', 'high'].includes(finding.severity)) {
      throw new Error('Malformed review finding');
    }
    const { severity, line } = finding;
    return { severity, line: Number.isInteger(line) && line >= 1 && line <= lastLine ? line : null };
  });
  return { answer: result.answer, findings };
}

function replayCli(jsonl) {
  const events = jsonl.split('\n').map(line => JSON.parse(line));
  const read = events.find(event => event.type === 'tool.execution_start' && event.data.toolName === 'view');
  const answer = events.findLast(event => event.type === 'assistant.message');
  return {
    path: read.data.arguments.path,
    artifactDigest: null,
    result: decodeReview(answer.data.content, null),
  };
}
