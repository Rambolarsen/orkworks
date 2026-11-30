import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';

export const MODEL = 'orkworks-plan-review-fixture';
const planA = '# Migration\nWrite in the new format.\n';
export const PLANS = Object.freeze({
  A: planA,
  B: planA + '## Rollback\nThe release owner restores the snapshot on the first failed read.\n',
});
const CALL_ID = 'plan-read';
const MAX_REQUESTS = 6;
const MAX_BODY_BYTES = 256 * 1024;

export function digest(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

export function observePlanRead(messages, plan) {
  const matching = messages.filter(message => message?.role === 'tool' && message.tool_call_id === CALL_ID);
  return matching.length === 1 && matching[0].content === plan ? digest(plan) : null;
}

export async function createProvider({ arm, revision, holdFinal = false }) {
  if (!['sdk', 'cli'].includes(arm) || !Object.hasOwn(PLANS, revision)) {
    throw new Error('Unknown preflight scenario');
  }
  const plan = PLANS[revision];
  const hold = Promise.withResolvers();
  const held = Promise.withResolvers();
  const disconnected = Promise.withResolvers();
  let requests = 0;
  let sentRead = false;
  let busy = false;
  let finalSent = false;
  let canceled = false;
  let planDigest = null;

  const server = createServer(async (req, res) => {
    if (req.method === 'GET' && req.url === '/v1/models') {
      return json(res, 200, { object: 'list', data: [{ id: MODEL, object: 'model', created: 0, owned_by: 'fixture' }] });
    }
    if (req.method !== 'POST' || req.url !== '/v1/chat/completions') {
      return json(res, 404, { error: 'Unknown fixture route' });
    }
    if (requests >= MAX_REQUESTS) {
      return json(res, 429, { error: 'Fixture request budget spent' });
    }
    const sequence = ++requests;
    if (busy || finalSent || canceled) {
      return json(res, 409, { error: 'Fixture already busy or settled' });
    }

    busy = true;
    try {
      const body = await readBody(req);
      if (body?.model !== MODEL || !Array.isArray(body.messages)) {
        return json(res, 400, { error: 'Unexpected fixture request' });
      }
      if (!sentRead) {
        sentRead = true;
        const { name, args } = arm === 'sdk'
          ? { name: 'read_selected_plan', args: {} }
          : { name: 'view', args: { path: 'plan.md' } };
        const tool_calls = [{
          id: CALL_ID, type: 'function', function: { name, arguments: JSON.stringify(args) },
        }];
        return completion(res, sequence, body.stream === true, { tool_calls }, 'tool_calls');
      }

      planDigest = observePlanRead(body.messages, plan);
      if (!planDigest) {
        return json(res, 422, { error: 'Exact plan bytes unconfirmed' });
      }
      if (holdFinal) {
        const closed = once(res, 'close').then(() => false);
        held.resolve();
        if (!(await Promise.race([hold.promise.then(() => true), closed])) || res.destroyed) {
          canceled = true;
          disconnected.resolve();
          return;
        }
      }
      const answer = revision === 'A'
        ? 'The rollback trigger is unspecified.'
        : 'The release owner restores the snapshot on the first failed read.';
      const findings = revision === 'A' ? [{ severity: 'high', line: 2 }] : [];
      completion(res, sequence, body.stream === true, { content: JSON.stringify({ answer, findings }) }, 'stop');
      finalSent = true;
    } catch (error) {
      if (!res.destroyed) json(res, error instanceof RangeError ? 413 : 400, { error: 'Invalid fixture request' });
    } finally {
      busy = false;
    }
  });

  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {
    url: 'http://127.0.0.1:' + server.address().port + '/v1',
    held: held.promise,
    disconnected: disconnected.promise,
    release: hold.resolve,
    receipt: () => ({ requests, planDigest, finalSent }),
    close: () => new Promise(resolve => {
      server.close(resolve);
      server.closeAllConnections();
      hold.resolve();
    }),
  };
}

async function readBody(req) {
  const pieces = [];
  let length = 0;
  for await (const piece of req) {
    length += piece.length;
    if (length > MAX_BODY_BYTES) throw new RangeError('Fixture body too large');
    pieces.push(piece);
  }
  return JSON.parse(Buffer.concat(pieces, length).toString('utf8'));
}

function json(res, status, data) {
  res.writeHead(status, { 'content-type': 'application/json' });
  res.end(JSON.stringify(data));
}

function completion(res, sequence, stream, message, finish_reason) {
  const base = { id: 'fixture-' + sequence, created: 0, model: MODEL };
  if (!stream) {
    return json(res, 200, {
      ...base,
      object: 'chat.completion',
      choices: [{ index: 0, message: { role: 'assistant', ...message }, finish_reason }],
    });
  }
  const delta = { role: 'assistant', ...message };
  if (delta.tool_calls) delta.tool_calls = delta.tool_calls.map((tool, index) => ({ index, ...tool }));
  const encode = (data, reason) => 'data: ' + JSON.stringify({
    ...base, object: 'chat.completion.chunk', choices: [{ index: 0, delta: data, finish_reason: reason }],
  }) + '\n\n';
  res.writeHead(200, { 'content-type': 'text/event-stream' });
  res.end(encode(delta, null) + encode({}, finish_reason) + 'data: [DONE]\n\n');
}

export async function stopOwnedChild(child, timeoutMs) {
  if (child.exitCode !== null || child.signalCode !== null) return { exited: true };
  const exited = once(child, 'exit', { signal: AbortSignal.timeout(timeoutMs) });
  child.kill();
  try {
    await exited;
    return { exited: true };
  } catch (error) {
    if (error.name !== 'AbortError') throw error;
    return { exited: false };
  }
}
