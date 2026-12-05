// Offline qualification fixture. This module never starts a runtime.
import { createHash } from 'node:crypto';
import { EventEmitter, once } from 'node:events';
import { createServer } from 'node:http';

export const model = 'orkworks-plan-review-fixture';
const firstPlan = '# Migration\nWrite in the new format.\n';
export const plans = Object.freeze({
  A: firstPlan,
  B: firstPlan + '## Rollback\nThe release owner restores the snapshot on the first failed read.\n',
});
export const planDigests = Object.freeze(Object.fromEntries(
  Object.entries(plans).map(([name, bytes]) => [name, createHash('sha256').update(bytes).digest('hex')]),
));

const maxRequests = 6;
const bodyLimit = 64 * 1024;
const caseLimitMs = 60_000;
const answers = {
  A: { answer: 'The plan gives no rollback trigger.', findings: [{ severity: 'high', line: 2 }] },
  B: { answer: 'Restore the snapshot.', findings: [] },
};

export async function startPeer({ plan, hold = false, timeoutMs = caseLimitMs }) {
  if (!Object.hasOwn(plans, plan)) throw new Error('Unknown fixture plan');
  if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > caseLimitMs) {
    throw new Error('Invalid fixture deadline');
  }
  const events = new EventEmitter();
  const gate = Promise.withResolvers();
  const call = { id: 'fixture-plan-read', type: 'function', function: { name: 'read_selected_plan', arguments: '{}' } };
  let requests = 0;
  let deliveredPlan = null;
  let held = false;
  let offeredRead = false;

  const server = createServer(async (request, response) => {
    if (request.method !== 'POST' || request.url !== '/v1/chat/completions') {
      response.writeHead(404, { connection: 'close' }).end();
      return;
    }
    if (requests === maxRequests) {
      response.writeHead(429, { connection: 'close' }).end();
      return;
    }
    requests++;
    let input;
    try {
      const chunks = [];
      let size = 0;
      for await (const chunk of request.iterator({ destroyOnReturn: false })) {
        size += chunk.length;
        if (size > bodyLimit) {
          response.writeHead(413, { connection: 'close' }).end();
          request.resume();
          return;
        }
        chunks.push(chunk);
      }
      input = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    } catch {
      if (!response.destroyed) response.writeHead(400, { connection: 'close' }).end();
      return;
    }
    if (input?.model !== model || !Array.isArray(input.messages) || input.messages.length === 0) {
      response.writeHead(422, { connection: 'close' }).end();
      return;
    }
    if (hold) {
      held = true;
      events.emit('held');
      await gate.promise;
      if (response.destroyed) return;
    }
    const read = input.messages.findLast(message => message?.role === 'tool');
    if (read !== undefined) {
      if (!offeredRead || read.tool_call_id !== call.id || read.content !== plans[plan]) {
        response.writeHead(422, { connection: 'close' }).end();
        return;
      }
      deliveredPlan = planDigests[plan];
      reply(response, input.stream, { content: JSON.stringify(answers[plan]) }, 'stop');
      return;
    }
    offeredRead = true;
    reply(response, input.stream, { content: null, tool_calls: [call] }, 'tool_calls');
  });

  server.maxConnections = maxRequests;
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  let closing;
  const deadline = setTimeout(close, timeoutMs);
  deadline.unref();
  function close() {
    if (!closing) {
      clearTimeout(deadline);
      closing = new Promise(resolve => {
        server.close(resolve);
        server.closeAllConnections();
        gate.resolve();
      });
    }
    return closing;
  }
  return {
    url: 'http://127.0.0.1:' + server.address().port + '/v1/chat/completions',
    events,
    observation: () => ({ requests, deliveredPlan, held }),
    release: gate.resolve,
    close,
  };
}

function reply(response, stream, payload, reason) {
  const envelope = { id: 'fixture-completion', model, created: 0 };
  const message = { role: 'assistant', ...payload };
  if (stream !== true) {
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify({
      ...envelope, object: 'chat.completion', choices: [{ index: 0, message, finish_reason: reason }],
    }));
    return;
  }
  response.writeHead(200, { 'content-type': 'text/event-stream' });
  const frame = (delta, finish_reason) => 'data: ' + JSON.stringify({
    ...envelope, object: 'chat.completion.chunk', choices: [{ index: 0, delta, finish_reason }],
  }) + '\n\n';
  if (message.tool_calls) message.tool_calls = message.tool_calls.map(tool => ({ ...tool, index: 0 }));
  response.end(frame(message, null) + frame({}, reason) + 'data: [DONE]\n\n');
}

export function readReceipt(receipt, { attempt: expectedAttempt, plan: expectedPlan }) {
  if (typeof expectedAttempt !== 'string' || !expectedAttempt || receipt?.attempt !== expectedAttempt) {
    throw new Error('Wrong attempt');
  }
  const { attempt, requests, deliveredPlan, held, canceled, exited } = receipt;
  if (!Number.isInteger(requests) || requests < 0 || requests > maxRequests) throw new Error('Invalid requests');
  if (!Object.hasOwn(plans, expectedPlan) || (deliveredPlan !== null && deliveredPlan !== planDigests[expectedPlan])) {
    throw new Error('Unexpected plan digest');
  }
  if ([held, canceled, exited].some(value => typeof value !== 'boolean')) throw new Error('Invalid lifecycle observation');
  if ((held && requests === 0) || (deliveredPlan !== null && requests < 2)) {
    throw new Error('Inconsistent request observations');
  }

  if (canceled) return { attempt, requests, deliveredPlan, held, exited, outcome: 'canceled', reply: null };
  const reply = receipt.reply;
  if (reply === null) return { attempt, requests, deliveredPlan, held, exited, outcome: 'unanswered', reply: null };
  if (typeof reply?.answer !== 'string' || !Array.isArray(reply.findings)) throw new Error('Invalid reply');
  const lineCount = deliveredPlan === null ? 0 : plans[expectedPlan].trimEnd().split('\n').length;
  const findings = reply.findings.map(finding => {
    if (!['low', 'medium', 'high'].includes(finding?.severity) ||
      (finding.line !== null && !Number.isInteger(finding.line))) throw new Error('Invalid reply finding');
    return { severity: finding.severity, line: finding.line >= 1 && finding.line <= lineCount ? finding.line : null };
  });
  return { attempt, requests, deliveredPlan, held, exited, outcome: 'answered', reply: { answer: reply.answer, findings } };
}
