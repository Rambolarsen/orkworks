import assert from 'node:assert/strict';
import { test } from 'node:test';

const selection = { threadId: 'root', worktree: 'verified-worktree-A', revision: 1 };
const plan = { type: 'plan', id: 'plan-1', text: '  # Plan\n- Verify café\n' };
const expected = { threadId: 'root', turnId: 'turn-1', itemId: plan.id, text: plan.text };
const preview = {
  id: 'root', name: 'Shared title', cwd: 'same display path',
  parentThreadId: null, forkedFromId: null, historyMode: 'paginated',
  ephemeral: false, turns: [],
};
const completedTurn = { id: expected.turnId, status: 'completed', itemsView: 'summary', items: [] };
const historyItem = { turnId: expected.turnId, item: plan };
const live = [
  { method: 'turn/plan/updated', params: { threadId: 'root', turnId: expected.turnId, plan: [{ step: 'Checklist' }] } },
  { method: 'item/plan/delta', params: { threadId: 'root', turnId: expected.turnId, itemId: plan.id, delta: 'Partial text' } },
  { method: 'item/completed', params: { threadId: 'fork', turnId: expected.turnId, item: plan } },
  { method: 'item/completed', params: { threadId: 'root', turnId: 'other-turn', item: plan } },
  { method: 'item/completed', params: { threadId: 'root', turnId: expected.turnId, item: plan } },
  { method: 'turn/completed', params: { threadId: 'root', turn: completedTurn } },
];

const readSteps = [
  ['initialize', { clientInfo: { name: 'fixture', title: 'Fixture', version: '0' }, capabilities: { experimentalApi: true } }, { userAgent: 'fixture' }],
  ['initialized', undefined, undefined],
  ['thread/read', { threadId: 'root', includeTurns: false }, { thread: preview }],
  ['thread/turns/list', { threadId: 'root', limit: 2, itemsView: 'summary' }, { data: [{ id: 'newer-turn', status: 'completed' }], nextCursor: 'turn-next' }],
  ['thread/turns/list', { threadId: 'root', limit: 2, itemsView: 'summary', cursor: 'turn-next' }, { data: [completedTurn], nextCursor: null }],
  ['thread/items/list', { threadId: 'root', turnId: expected.turnId, limit: 2 }, { data: [{ turnId: expected.turnId, item: { type: 'agentMessage', id: 'message-1', text: 'Different item' } }], nextCursor: 'item-next' }],
  ['thread/items/list', { threadId: 'root', turnId: expected.turnId, limit: 2, cursor: 'item-next' }, { data: [historyItem], nextCursor: null }],
];

function replay(change = (_index, response) => response, current = () => selection, root = { ...selection }) {
  let requests = 0;
  let now = 0;
  const result = planFromHistory({
    expected: planFromLive(live, selection.threadId, expected.turnId), selection, root, current, now: () => now,
    exchange(method, params) {
      const index = requests++;
      const [wantedMethod, wantedParams, response] = readSteps[index];
      assert.deepEqual([method, params], [wantedMethod, wantedParams]);
      return change(index, response, () => { now = 2_001; });
    },
  });
  return { result, requests };
}

function completedPlan(items) {
  if (items.length !== 1) return null;
  const [item] = items;
  return typeof item.id === 'string' && item.id.length > 0 &&
    typeof item.text === 'string' && item.text.length > 0 ? item : null;
}

function planFromLive(events, threadId, turnId) {
  const turns = events.filter(({ method, params }) =>
    method === 'turn/completed' && params.threadId === threadId && params.turn.id === turnId);
  if (turns.length !== 1 || turns[0].params.turn.status !== 'completed') return null;

  const item = completedPlan(events
    .filter(({ method, params }) =>
      method === 'item/completed' && params.threadId === threadId &&
      params.turnId === turnId && params.item.type === 'plan')
    .map(({ params }) => params.item));
  return item && { threadId, turnId, itemId: item.id, text: item.text };
}

function planFromHistory({ expected, selection, root, current, now, exchange }) {
  const { threadId, turnId } = expected;
  const matchesSelection = (candidate) => candidate?.threadId === selection.threadId &&
    candidate.worktree === selection.worktree && candidate.revision === selection.revision;
  if (threadId !== selection.threadId || !matchesSelection(root) || !matchesSelection(current())) return null;

  const deadline = now() + 2_000;
  let remainingBytes = 64 * 1024;
  function read(method, params) {
    if (now() >= deadline || !matchesSelection(current())) return null;
    const result = exchange(method, params);
    if (result == null || now() >= deadline) return null;
    remainingBytes -= Buffer.byteLength(JSON.stringify(result));
    return remainingBytes >= 0 ? result : null;
  }

  function pages(method, params) {
    const rows = [];
    let cursor;
    const limit = 2;
    for (let page = 0; page < 2; page++) {
      const response = read(method, { ...params, limit, ...(cursor === undefined ? {} : { cursor }) });
      if (!Array.isArray(response?.data) || response.data.length > limit) return null;
      rows.push(...response.data);
      if (response.nextCursor === null) return rows;
      if (typeof response.nextCursor !== 'string' || !response.nextCursor || response.nextCursor === cursor) return null;
      cursor = response.nextCursor;
    }
    return null;
  }

  if (!read('initialize', {
    clientInfo: { name: 'fixture', title: 'Fixture', version: '0' },
    capabilities: { experimentalApi: true },
  }) || !matchesSelection(current())) return null;
  exchange('initialized');

  const { thread } = read('thread/read', { threadId, includeTurns: false }) ?? {};
  if (thread?.id !== threadId || thread.parentThreadId !== null || thread.forkedFromId !== null ||
      thread.historyMode !== 'paginated' || thread.ephemeral !== false) return null;

  const turns = pages('thread/turns/list', { threadId, itemsView: 'summary' });
  if (!turns || turns.some((turn) => typeof turn?.id !== 'string')) return null;
  const matchingTurns = turns.filter((turn) => turn.id === turnId);
  if (matchingTurns.length !== 1 || matchingTurns[0].status !== 'completed') return null;

  const items = pages('thread/items/list', { threadId, turnId });
  if (!items || items.some((entry) => entry?.turnId !== turnId || typeof entry.item?.id !== 'string')) return null;

  const item = completedPlan(items.map((entry) => entry.item).filter((item) => item.type === 'plan'));
  if (!item || item.id !== expected.itemId || item.text !== expected.text || !matchesSelection(current())) return null;
  return { threadId, turnId, itemId: item.id, text: item.text };
}

test('live preview preserves the exact completed plan text and IDs', () => {
  assert.deepEqual(planFromLive(live, selection.threadId, expected.turnId), expected);
});

for (const [name, events] of [
  ['deltas and checklist alone', live.slice(0, 2)],
  ['same turn and item from a fork or another turn', [...live.slice(0, 4), live[5]]],
  ['empty completed plan text', [...live.slice(0, 4), { ...live[4], params: { ...live[4].params, item: { ...plan, text: '' } } }, live[5]]],
  ['missing turn completion', live.slice(0, 5)],
  ['interrupted turn', [...live.slice(0, 5), { ...live[5], params: { ...live[5].params, turn: { ...completedTurn, status: 'interrupted' } } }]],
  ['multiple completed plans', [...live, { ...live[4], params: { ...live[4].params, item: { ...plan, id: 'another-plan' } } }]],
]) {
  test(`live preview is unavailable with ${name}`, () => {
    assert.equal(planFromLive(events, selection.threadId, expected.turnId), null);
  });
}

test('saved preview recovers exact text and IDs on later pages within the read-only trace', () => {
  assert.deepEqual(replay(), { result: expected, requests: readSteps.length });
});

for (const [name, index, response, requestCount] of [
  ['a same-title fork', 2, { thread: { ...preview, id: 'fork', forkedFromId: 'root' } }, 3],
  ['subagent lineage', 2, { thread: { ...preview, parentThreadId: 'parent' } }, 3],
  ['ephemeral history', 2, { thread: { ...preview, ephemeral: true } }, 3],
  ['unsupported history', 2, { thread: { ...preview, historyMode: 'legacy' } }, 3],
  ['an unavailable history route', 3, null, 4],
  ['a malformed turn row', 4, { data: [null], nextCursor: null }, 5],
  ['a failed turn', 4, { data: [{ ...completedTurn, status: 'failed' }], nextCursor: null }, 5],
  ['turn pagination beyond the bound', 4, { data: [completedTurn], nextCursor: 'turn-third' }, 5],
  ['a repeated item cursor', 6, { data: [historyItem], nextCursor: 'item-next' }, 7],
  ['a malformed item row', 6, { data: [null, historyItem], nextCursor: null }, 7],
  ['another turn’s item', 6, { data: [{ ...historyItem, turnId: 'other-turn' }], nextCursor: null }, 7],
  ['a missing plan', 6, { data: [], nextCursor: null }, 7],
  ['a different item ID', 6, { data: [{ ...historyItem, item: { ...plan, id: 'other-plan' } }], nextCursor: null }, 7],
  ['changed text', 6, { data: [{ ...historyItem, item: { ...plan, text: plan.text.trim() } }], nextCursor: null }, 7],
  ['ambiguous plans', 6, { data: [historyItem, { ...historyItem, item: { ...plan, id: 'other-plan' } }], nextCursor: null }, 7],
  ['an oversized page', 6, { data: [{ ...historyItem, item: { ...plan, text: 'x'.repeat(65_536) } }], nextCursor: null }, 7],
]) {
  test(`saved preview is unavailable with ${name}`, () => {
    assert.deepEqual(replay((at, original) => at === index ? response : original), { result: null, requests: requestCount });
  });
}

test('saved preview rejects an unknown root before reading', () => {
  assert.deepEqual(replay(undefined, undefined, null), { result: null, requests: 0 });
});

test('saved preview rejects a sibling worktree before reading', () => {
  assert.deepEqual(replay(undefined, undefined, { ...selection, worktree: 'verified-worktree-B' }), { result: null, requests: 0 });
});

test('saved preview discards a result after a selection revision change', () => {
  let current = selection;
  const outcome = replay((index, response) => {
    if (index === 6) current = { ...selection, revision: 2 };
    return response;
  }, () => current);
  assert.deepEqual(outcome, { result: null, requests: 7 });
});

test('saved preview stops when the elapsed budget expires', () => {
  const outcome = replay((index, response, expire) => {
    if (index === 3) expire();
    return response;
  });
  assert.deepEqual(outcome, { result: null, requests: 4 });
});
