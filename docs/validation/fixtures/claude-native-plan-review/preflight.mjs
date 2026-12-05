// Synthetic preflight only. This fixture never starts Claude or calls a provider.
import { createHash, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createReadStream } from 'node:fs';
import { createServer } from 'node:http';

export const approvedPlans = Object.freeze({
  A: '# Synthetic plan\r\nCheck café and ☃ without editing.\r\n',
  B: '# Synthetic plan\r\nRequire a rollback check for café and ☃.\r\n',
});
const model = 'orkworks-claude-review-fixture';
const maxRequests = 8;
const maxBodyBytes = 256 * 1024;
const maxDeadlineMs = 45_000;
const digest = text => createHash('sha256').update(text, 'utf8').digest('hex');

export async function startReviewPeer({ revision = 'A', behavior = 'complete', deadlineMs = maxDeadlineMs } = {}) {
  if (!Object.hasOwn(approvedPlans, revision) || !['complete', 'hold', 'disconnect'].includes(behavior) ||
      !Number.isInteger(deadlineMs) || deadlineMs < 1 || deadlineMs > maxDeadlineMs) {
    throw new Error('Invalid synthetic case');
  }
  const plan = approvedPlans[revision];
  const replies = [
    { type: 'tool_use', id: 'toolu_fixture_review', name: 'Agent',
      input: { description: 'Review synthetic plan', prompt: plan, subagent_type: 'general-purpose' } },
    { type: 'text', text: 'Synthetic review finding.' },
    { type: 'text', text: 'Synthetic parent completed.' },
  ];
  const gate = Promise.withResolvers();
  const held = Promise.withResolvers();
  const observations = [];
  let requests = 0;
  let busy = false;
  let disconnected = false;

  const server = createServer(async (request, response) => {
    if (++requests > maxRequests) return reject(request, response, 429);
    if (request.method !== 'POST' || request.url !== '/v1/messages') return reject(request, response, 404);
    if (request.headers['x-api-key'] !== 'fixture-only') return reject(request, response, 401);
    if (busy || disconnected || observations.length === replies.length) return reject(request, response, 409);

    busy = true;
    try {
      const input = await readBody(request);
      if (input?.model !== model || !Array.isArray(input.messages) || input.messages.length === 0) {
        return reject(request, response, 422);
      }

      const index = observations.length;
      const id = 'req_fixture_' + randomUUID();
      const observation = { id, planDigest: observePlan(input.messages, plan), replyFinished: false };
      observations.push(observation);
      if (index === 1 && behavior === 'disconnect') {
        disconnected = true;
        response.destroy();
        return;
      }
      if (index === 1 && behavior === 'hold') {
        const closed = once(response, 'close').then(() => false);
        held.resolve();
        if (!(await Promise.race([gate.promise.then(() => true), closed])) || response.destroyed) {
          disconnected = true;
          return;
        }
      }
      response.once('finish', () => { observation.replyFinished = response.statusCode === 200; });
      reply(response, id, input.stream === true, replies[index]);
    } catch (error) {
      if (!response.destroyed) reject(request, response, error instanceof RangeError ? 413 : 400);
    } finally {
      busy = false;
    }
  });

  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const deadline = setTimeout(close, deadlineMs);
  deadline.unref();
  let closing;
  function close() {
    if (!closing) {
      clearTimeout(deadline);
      closing = new Promise((resolve, rejectClose) => {
        server.close(error => error ? rejectClose(error) : resolve());
        server.closeAllConnections();
        gate.resolve();
        held.resolve();
      });
    }
    return closing;
  }

  return {
    url: 'http://127.0.0.1:' + server.address().port,
    held: held.promise,
    release: gate.resolve,
    observations: () => observations.map(row => ({ ...row })),
    close,
  };
}

function observePlan(messages, plan) {
  const planTexts = messages.flatMap(message => {
    if (message?.role !== 'user') return [];
    const { content } = message;
    if (typeof content === 'string') return [content];
    if (!Array.isArray(content)) return [null];
    return content.filter(block => block?.type === 'text').map(block => block.text);
  });
  return planTexts.length === 1 && planTexts[0] === plan ? digest(plan) : null;
}

async function readBody(request) {
  const pieces = [];
  let size = 0;
  for await (const chunk of request.iterator({ destroyOnReturn: false })) {
    size += chunk.length;
    if (size > maxBodyBytes) throw new RangeError('Fixture body too large');
    pieces.push(chunk);
  }
  return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(pieces, size)));
}

function reject(request, response, status) {
  request.resume();
  response.writeHead(status, { connection: 'close' }).end();
}

function reply(response, id, stream, block) {
  const stopReason = block.type === 'tool_use' ? 'tool_use' : 'end_turn';
  const message = {
    id: 'msg_' + id, type: 'message', role: 'assistant', model,
    content: [], stop_reason: null, stop_sequence: null,
    usage: { input_tokens: 1, output_tokens: 1 },
  };
  if (!stream) {
    response.writeHead(200, { 'content-type': 'application/json', 'request-id': id });
    response.end(JSON.stringify({ ...message, content: [block], stop_reason: stopReason }));
    return;
  }

  const initial = block.type === 'tool_use' ? { ...block, input: {} } : { ...block, text: '' };
  const delta = block.type === 'tool_use'
    ? { type: 'input_json_delta', partial_json: JSON.stringify(block.input) }
    : { type: 'text_delta', text: block.text };
  const frames = [
    { type: 'message_start', message },
    { type: 'content_block_start', index: 0, content_block: initial },
    { type: 'content_block_delta', index: 0, delta },
    { type: 'content_block_stop', index: 0 },
    { type: 'message_delta', delta: { stop_reason: stopReason, stop_sequence: null }, usage: { output_tokens: 1 } },
    { type: 'message_stop' },
  ];
  response.writeHead(200, { 'content-type': 'text/event-stream', 'request-id': id });
  response.end(frames.map(frame => 'event: ' + frame.type + '\ndata: ' + JSON.stringify(frame) + '\n\n').join(''));
}

const unavailable = 'unavailable';
const hexDigest = /^[0-9a-f]{64}$/;
const identifier = value => typeof value === 'string' && value.length > 0;

export async function matchesArtifactPin(file, pin) {
  if (typeof pin !== 'string') return false;
  const isArchive = /^sha512-[A-Za-z0-9+/]{86}==$/.test(pin);
  if (!isArchive && !hexDigest.test(pin)) return false;
  const hash = createHash(isArchive ? 'sha512' : 'sha256');
  const expected = isArchive ? pin.slice('sha512-'.length) : pin;
  try {
    for await (const chunk of createReadStream(file)) hash.update(chunk);
    return hash.digest(isArchive ? 'base64' : 'hex') === expected;
  } catch {
    return false;
  }
}

// Live, peer, saved and lifecycle observations are supplied by separate
// fixture actors. The peer's observation alone never identifies a child.
export function verifyReviewEvidence(expected, evidence) {
  const { live, peer, saved, lifecycle } = evidence ?? {};
  if (!expected || !live || !Array.isArray(peer) || !Array.isArray(saved) || !lifecycle) return unavailable;
  if (![expected.attempt, expected.worktree, expected.session, expected.requestUuid,
    live.agentCall, live.child, live.output, live.childRequest].every(identifier) ||
    typeof expected.planDigest !== 'string' || !hexDigest.test(expected.planDigest) ||
    typeof live.outputDigest !== 'string' || !hexDigest.test(live.outputDigest)) return unavailable;

  if (live.attempt !== expected.attempt || live.worktree !== expected.worktree || live.session !== expected.session ||
      !Array.isArray(live.requestUuids) || live.requestUuids.length !== 1 || live.requestUuids[0] !== expected.requestUuid ||
      live.outcome !== 'success' || live.resultFor !== live.agentCall ||
      !Number.isSafeInteger(live.callSequence) || !Number.isSafeInteger(live.resultSequence) ||
      live.callSequence < 1 || live.resultSequence <= live.callSequence ||
      lifecycle.attempt !== expected.attempt || lifecycle.canceled !== false ||
      lifecycle.ownerExited !== true || lifecycle.treeSettled !== true) return unavailable;

  const matches = peer.filter(row => row?.id === live.childRequest);
  if (matches.length !== 1 || matches[0].planDigest !== expected.planDigest ||
      matches[0].replyFinished !== true) return unavailable;
  const savedMatches = saved.filter(row => row?.worktree === expected.worktree &&
    row.session === expected.session && row.agentCall === live.agentCall);
  if (savedMatches.length !== 1) return unavailable;
  const [original] = savedMatches;
  if (original.child !== live.child || original.output !== live.output ||
      original.outputDigest !== live.outputDigest) return unavailable;
  return 'synthetic-complete';
}
