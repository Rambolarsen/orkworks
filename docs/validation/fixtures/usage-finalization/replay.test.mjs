import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { interrupt, runChild } from './writer-process.mjs';
import { withWorkspace as reopen, provision, recoverDeletion, restore, retainDeletion, transition, snapshot } from './model.mjs';

const key = [1, 'a'.repeat(64), 'b'.repeat(64)];
const actor = { key, stream: 'adapter', generation: 1 };
const payload = '[2,"nonce","complete"]';
// Independent SHA-256 vector for the domain, LF and exact control bytes.
const digest = '628763ba60d39424826ccf296358bf2c6482f7d6a231f4091af0b4b63c8fcf21';
const states = [
  [0, 2, null, null, null],
  [1, 2, 'nonce', null, null],
  [2, 2, 'nonce', digest, 'complete'],
];
const receipt = JSON.stringify([key, 'adapter', states[2]]);
const steps = [
  { op: 'declare', boundary: 2, actor },
  { op: 'close', generation: 1, nonce: 'nonce' },
  { op: 'record', payload, actor },
];

function fixture(t, count = 0) {
  const dir = mkdtempSync(join(tmpdir(), 'usage-replay-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, 'fixture.db');
  reopen(file, () => {}, actor);
  for (const step of steps.slice(0, count)) apply(file, step);
  return file;
}

const apply = (file, step) => reopen(file, db => transition(db, step));
const inspect = (file, now = 0) => reopen(file, db => {
  assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check, 'ok');
  return snapshot(db, now);
});

for (const [index, step] of steps.entries()) {
  for (const point of ['before', 'after']) {
    test(`writer dies ${point} ${step.op} commit`, (t) => {
      const file = fixture(t, index);
      const before = inspect(file);
      interrupt(file, step, point);
      const recovered = inspect(file);
      if (point === 'before') assert.deepEqual(recovered, before);
      else assert.deepEqual(recovered.state, states[index]);
      const retry = index === 1 && point === 'after' ? { ...step, nonce: 'replacement' } : step;
      const result = apply(file, retry);
      const saved = inspect(file);
      if (point === 'after') assert.deepEqual(saved, recovered);
      assert.deepEqual(saved.state, states[index]);
      assert.equal(saved.closed, index > 0);
      assert.equal(saved.slots, 1);
      assert.equal(saved.high, 2);
      assert.equal(saved.revision, index + 1);
      if (index === 1) assert.equal(result, 'nonce');
      if (index === 2) assert.equal(result, receipt);
      for (const next of steps.slice(index + 1)) apply(file, next);
      const final = inspect(file);
      assert.equal(apply(file, steps[2]), receipt);
      assert.deepEqual(inspect(file), final);
    });
  }
}

test('changed bytes and stale authority cannot alter a receipt', (t) => {
  const file = fixture(t, 3);
  const saved = inspect(file);
  for (const change of [
    { payload: payload + ' ' }, { payload: '[2,"nonce","partial"]' },
    { payload: '[2,"wrong","complete"]' }, { payload: '[1,"nonce","complete"]' },
    { payload: payload.padEnd(1025) },
    { actor: { ...actor, stream: 'other' } },
    { actor: { ...actor, generation: 2 } },
    { actor: { ...actor, key: [1, key[1], 'c'.repeat(64)] } },
    { actor: { ...actor, key: [1, 'd'.repeat(64), key[2]] } },
  ]) {
    assert.throws(() => apply(file, { ...steps[2], ...change }), /conflict|stale|invalid/);
    assert.deepEqual(inspect(file), saved);
  }
});

test('late events invalidate a low boundary and cannot reopen a closed stream', (t) => {
  const file = fixture(t, 1);
  assert.throws(() => apply(file, { ...steps[0], boundary: 3 }), /conflict/);
  assert.throws(() => apply(file, steps[2]), /invalid/);
  apply(file, { op: 'event', sequence: 3, actor });
  assert.equal(apply(file, steps[1]), null);
  assert.deepEqual(inspect(file).state, states[0]);
  assert.equal(inspect(file).closed, true);
  assert.throws(() => apply(file, steps[2]), /invalid/);
  assert.throws(() => apply(file, { op: 'event', sequence: 4, actor }), /closed/);
});

test('terminal without declaration stays closed and cannot acquire a slot', (t) => {
  const file = fixture(t);
  assert.equal(apply(file, steps[1]), null);
  assert.throws(() => apply(file, steps[0]), /closed/);
  assert.equal(inspect(file).slots, 0);
});

for (const [name, sequence, boundary] of [['missing tail', 3, 4], ['gap', 4, 4]]) {
  test(name + ' prevents complete coverage', (t) => {
    const file = fixture(t);
    apply(file, { op: 'event', sequence, actor });
    apply(file, { ...steps[0], boundary });
    apply(file, steps[1]);
    apply(file, { ...steps[2], payload: JSON.stringify([boundary, 'nonce', 'complete']) });
    assert.equal(inspect(file).state[4], 'partial');
  });
}

for (const column of ['k', 'stream']) {
  test('a mismatched stored ' + column + ' cannot be replayed', (t) => {
    const file = fixture(t, 3);
    reopen(file, db => db.prepare(`UPDATE usage_finalizations SET ${column}=?`)
      .run(Buffer.from('"different"')));
    assert.throws(() => apply(file, steps[2]), /broken binding/);
  });
}

test('an invalid first control leaves the closed nonce retryable', (t) => {
  const file = fixture(t, 2);
  const before = inspect(file);
  for (const invalid of ['[2,"nonce","complete",true]', '[2,"other","complete"]',
    payload.padEnd(1025), '[2,"nonce",']) {
    assert.throws(() => apply(file, { ...steps[2], payload: invalid }), /invalid control/);
    assert.deepEqual(inspect(file), before);
  }
  assert.equal(apply(file, steps[2]), receipt);
});

test('revocation fences an otherwise identical retry', (t) => {
  const file = fixture(t, 3);
  reopen(file, db => db.exec('UPDATE source SET revoked=1'));
  const before = inspect(file);
  assert.throws(() => apply(file, steps[2]), /stale/);
  assert.deepEqual(inspect(file), before);
});

test('invalid boundaries cannot reserve a slot', (t) => {
  const file = fixture(t);
  for (const boundary of [0, 1.5, '2', 2147483648]) {
    assert.throws(() => apply(file, { ...steps[0], boundary }), /invalid boundary/);
  }
  assert.equal(inspect(file).slots, 0);
});

test('adapter restart prevents complete coverage across the interruption', (t) => {
  const file = fixture(t, 1);
  apply(file, { op: 'restart', generation: 1 });
  assert.equal(apply(file, steps[1]), null);
  assert.throws(() => apply(file, steps[2]), /stale/);
  const replacement = { ...actor, stream: 'replacement' };
  assert.throws(() => apply(file, { ...steps[2], actor: replacement }), /stale/);
  assert.equal(inspect(file).state[4], null);
});

// The fixture closes the assignment and records the receipt at time zero.
const day = 86_400_000;

test('receipt authority ends before retained evidence expires', (t) => {
  const file = fixture(t, 3);
  assert.equal(apply(file, { ...steps[2], now: day - 1 }), receipt);
  assert.throws(() => apply(file, { ...steps[2], now: day }), /expired/);
  apply(file, { op: 'expire', generation: 1, now: 30 * day - 1 });
  const retained = inspect(file, 30 * day - 1);
  assert.equal(retained.coverage, 'complete');
  assert.equal(retained.slots, 1);
  assert.equal(inspect(file, 30 * day).coverage, 'unknown');
});

for (const point of ['before', 'after']) {
  for (const early of [true, false]) {
    const op = early ? 'evict' : 'expire';
    test(`writer dies ${point} ${op} commit`, (t) => {
      const file = fixture(t, 3);
      const now = early ? day - 2 : 30 * day;
      const step = { op, generation: 1, now };
      const before = inspect(file, now);
      interrupt(file, step, point);
      const recovered = inspect(file, now);
      if (point === 'before') assert.deepEqual(recovered, before);
      apply(file, step);
      const saved = inspect(file, now);
      if (point === 'after') assert.deepEqual(saved, recovered);
      assert.equal(saved.raw, false);
      assert.equal(saved.coverage, 'unknown');
      assert.equal(saved.high, 2);
      assert.equal(saved.closed, true);
      assert.equal(saved.slots, early ? 1 : 0);
      if (early) {
        assert.equal(apply(file, { ...steps[2], now: day - 1 }), receipt);
        assert.equal(inspect(file, day - 1).coverage, 'unknown');
        apply(file, { op: 'expire', generation: 1, now: day });
      }
      const deadline = early ? day : now;
      assert.equal(inspect(file, deadline).slots, 0);
      assert.throws(() => apply(file, { ...steps[2], now: deadline }), /expired/);
      assert.throws(() => apply(file, { ...steps[0], now: deadline }), /closed/);
    });
  }

  for (const op of ['clear', 'delete']) {
    for (const count of [1, 2, 3]) {
      test(`writer dies ${point} ${op} commit after ${steps[count - 1].op}`, (t) => {
        const file = fixture(t, count);
        const step = { op, generation: actor.generation, now: 100 };
        const before = inspect(file, step.now);
        interrupt(file, step, point);
        const recovered = inspect(file, step.now);
        if (point === 'before') {
          assert.deepEqual(recovered, before);
          apply(file, step);
        }
        const saved = inspect(file, step.now);
        assert.equal(saved.generation, 2);
        assert.equal(saved.deleted, op === 'delete');
        assert.equal(saved.fenceUntil, step.now + day);
        assert.equal(saved.actor, null);
        assert.equal(saved.slots, 0);
        assert.equal(saved.raw, false);
        assert.equal(saved.coverage, 'unknown');
        apply(file, { ...step, now: 200 });
        assert.deepEqual(inspect(file, 200), saved);
        for (const now of [200, saved.fenceUntil - 1, saved.fenceUntil]) {
          for (const request of [steps[0], steps[2], { op: 'event', actor, sequence: 3 }]) {
            assert.throws(() => apply(file, { ...request, now }), /stale/);
          }
          assert.equal(inspect(file, now).slots, 0);
          assert.equal(inspect(file, now).fenced, now < saved.fenceUntil);
        }
      });
    }
  }
}

test('eviction before the first receipt cannot create a replayable claim', (t) => {
  const file = fixture(t, 2);
  apply(file, { op: 'evict', generation: 1, now: 1 });
  const before = inspect(file, 1);
  assert.throws(() => apply(file, { ...steps[2], now: 2 }), /expired/);
  assert.deepEqual(inspect(file, 2), before);
});

test('a stale deletion cannot clear a different evidence generation', (t) => {
  const file = fixture(t, 3);
  const before = inspect(file);
  apply(file, { op: 'delete', generation: 0, now: 1 });
  assert.deepEqual(inspect(file, 1), before);
  assert.equal(apply(file, { ...steps[2], now: 1 }), receipt);
});

// Hold one write transaction open while a second connection attempts admission.
// Retry on that same connection so a stale read cannot hide behind a fresh handle.
function contend(file, first, second, check, { rollback = false } = {}) {
  reopen(file, writer => reopen(file, rival => {
    rival.exec('PRAGMA busy_timeout=0');
    const before = snapshot(rival);
    let attempted = false;
    const run = () => transition(writer, first, point => {
      if (point !== 'before') return;
      assert.deepEqual(snapshot(rival), before);
      assert.throws(() => transition(rival, second), { code: 'ERR_SQLITE_ERROR', errcode: 5 });
      attempted = true;
      if (rollback) throw Error('injected rollback');
    });
    let result;
    if (rollback) {
      assert.throws(run, /injected rollback/);
      assert.deepEqual(snapshot(rival), before);
    } else {
      result = run();
    }
    assert.ok(attempted, 'expected the second writer to encounter SQLITE_BUSY');
    check(result, () => transition(rival, second));
  }));
}

test('two identical submissions return the same single committed receipt', (t) => {
  const file = fixture(t, 2);
  contend(file, steps[2], steps[2], (first, retry) => {
    assert.equal(first, receipt);
    assert.equal(retry(), receipt);
  });
  const saved = inspect(file);
  assert.equal(saved.slots, 1);
  assert.equal(saved.revision, 3);
  assert.equal(saved.high, 2);
  assert.deepEqual(saved.state, states[2]);
});

const changed = { ...steps[2], payload: payload + ' ' };
for (const [first, second] of [[steps[2], changed], [changed, steps[2]]]) {
  test(`first committed bytes win when the payload is ${first.payload.length} bytes`, (t) => {
    const file = fixture(t, 2);
    contend(file, first, second, (winner, retry) => {
      const committed = inspect(file);
      assert.throws(retry, /conflict/);
      assert.equal(apply(file, first), winner);
      assert.deepEqual(inspect(file), committed);
      assert.equal(committed.revision, 3);
      assert.equal(committed.slots, 1);
    });
  });
}

test('a rolled-back submission does not reserve the receipt for its bytes', (t) => {
  const file = fixture(t, 2);
  contend(file, changed, steps[2], (_, retry) => {
    assert.equal(retry(), receipt);
  }, { rollback: true });
  assert.throws(() => apply(file, changed), /conflict/);
  assert.equal(inspect(file).revision, 3);
});

for (const op of ['clear', 'delete']) {
  const removal = { op, generation: actor.generation, now: 100 };
  const request = { ...steps[2], now: removal.now };
  for (const count of [2, 3]) {
    const action = count === 2 ? 'first receipt' : 'receipt replay';
    for (const removalFirst of [true, false]) {
      const order = removalFirst ? 'before' : 'after';
      test(`${op} commits ${order} ${action} under contention`, (t) => {
        const file = fixture(t, count);
        if (removalFirst) {
          contend(file, removal, request, (_, retry) => assert.throws(retry, /stale/));
        } else {
          contend(file, request, removal, (result, retry) => {
            assert.equal(result, receipt);
            assert.equal(inspect(file).revision, 3);
            retry();
          });
        }
        const removed = inspect(file, removal.now);
        assert.equal(removed.generation, 2);
        assert.equal(removed.deleted, op === 'delete');
        assert.equal(removed.slots, 0);
        assert.equal(removed.actor, null);
        assert.equal(removed.raw, false);
        assert.equal(removed.coverage, 'unknown');
        assert.equal(removed.fenceUntil, removal.now + day);
        assert.throws(() => apply(file, { ...steps[2], now: 101 }), /stale/);
        assert.deepEqual(inspect(file, 101), removed);
      });
    }
  }

  test(`competing ${op} retries advance the generation only once`, (t) => {
    const file = fixture(t, 3);
    contend(file, removal, { ...removal, now: 200 }, (_, retry) => retry());
    const saved = inspect(file, 200);
    assert.equal(saved.generation, 2);
    assert.equal(saved.fenceUntil, removal.now + day);
  });

  test(`rolled-back ${op} preserves replay authority`, (t) => {
    const file = fixture(t, 3);
    const before = inspect(file);
    contend(file, removal, request, (_, retry) => {
      assert.equal(retry(), receipt);
    }, { rollback: true });
    assert.deepEqual(inspect(file), before);
  });
}

// Preload declared rows in one setup transaction. All competing requests use
// the same transition path as the crash and replay tests.
function launch(id) {
  return { ...actor, stream: 'stream-' + id, key: [1, key[1], id.toString(16).padStart(64, '0')] };
}

const declare = actor => ({ op: 'declare', boundary: 2, actor });
const left = launch(1001);
const right = launch(1002);

function atCapacity(t, limit) {
  const file = fixture(t, 3);
  fillToLastSlot(file, limit, 1);
  return file;
}

function fillToLastSlot(file, limit, generation) {
  const producerFor = id => ({ ...launch(id), generation });
  reopen(file, db => {
    db.exec('BEGIN');
    // The recorded fixture receipt belongs to assignment 1. Fill each other
    // assignment with at most 64 launches, leaving exactly one slot free.
    const seed = db.prepare('INSERT INTO usage_finalizations VALUES (?,?,?,?)');
    const blob = value => Buffer.from(JSON.stringify(value));
    const link = blob({ changeDigest: 'c'.repeat(64), commitSequence: '1', storageEpoch: 'd'.repeat(64) });
    for (let i = 1; i <= limit - 2; i++) {
      const producer = producerFor(i);
      provision(db, producer, limit === 64 ? 1 : 2 + Math.floor((i - 1) / 64));
      seed.run(blob(producer.key), blob(producer.stream), blob(states[0]), link);
    }
    provision(db, producerFor(1001), limit === 64 ? 1 : 20);
    provision(db, producerFor(1002), limit === 64 ? 1 : 21);
    provision(db, producerFor(1003), 22);
    db.exec('COMMIT');
  });
  assert.equal(inspect(file).slots, limit - 1);
}

for (const limit of [64, 1000]) {
  test(`only one writer takes slot ${limit} and existing phases can still advance`, (t) => {
    const file = atCapacity(t, limit);
    contend(file, declare(left), declare(right), (_, retry) => {
      assert.throws(retry, /evidence_capacity/);
    });
    apply(file, declare(left));
    assert.equal(apply(file, { ...steps[1], stream: left.stream }), 'nonce');
    const record = { ...steps[2], actor: left };
    const result = apply(file, record);
    assert.equal(result, JSON.stringify([left.key, left.stream, states[2]]));
    assert.equal(apply(file, record), result);
    assert.equal(apply(file, steps[2]), receipt);
    assert.throws(() => apply(file, declare(right)), /evidence_capacity/);
    assert.equal(inspect(file).slots, limit);
    if (limit === 64) {
      apply(file, declare(launch(1003)));
      assert.equal(inspect(file).slots, 65);
    }
  });

  test(`rolling back the last slot at ${limit} lets the blocked writer take it`, (t) => {
    const file = atCapacity(t, limit);
    contend(file, declare(left), declare(right), (_, retry) => retry(), { rollback: true });
    assert.equal(inspect(file).slots, limit);
    assert.throws(() => apply(file, declare(left)), /evidence_capacity/);
    apply(file, declare(right));
    assert.equal(apply(file, steps[2]), receipt);
  });

  for (const point of ['before', 'after']) {
    test(`crash ${point} reserving slot ${limit} leaves one winner after retry`, (t) => {
      const file = atCapacity(t, limit);
      interrupt(file, declare(left), point);
      const committed = point === 'after';
      assert.equal(inspect(file).slots, committed ? limit : limit - 1);
      const winner = committed ? left : right;
      const loser = committed ? right : left;
      apply(file, declare(winner));
      assert.throws(() => apply(file, declare(loser)), /evidence_capacity/);
      assert.equal(inspect(file).slots, limit);
      assert.equal(apply(file, steps[2]), receipt);
    });

    test(`crash ${point} release at ${limit} preserves unrelated rows and frees one slot`, (t) => {
      const file = atCapacity(t, limit);
      apply(file, declare(left));
      apply(file, { ...steps[1], stream: left.stream });
      const other = { ...steps[2], actor: left };
      const preserved = apply(file, other);
      apply(file, { op: 'evict', generation: 1, now: day - 1 });
      assert.throws(() => apply(file, declare(right)), /evidence_capacity/);
      const release = { op: 'expire', generation: 1, now: day };
      interrupt(file, release, point);
      assert.equal(inspect(file, day).slots, point === 'before' ? limit : limit - 1);
      if (point === 'before') assert.throws(() => apply(file, declare(right)), /evidence_capacity/);
      apply(file, release);
      apply(file, release);
      assert.equal(inspect(file, day).slots, limit - 1);
      apply(file, declare(right));
      assert.equal(inspect(file, day).slots, limit);
      const survivor = reopen(file, db => snapshot(db, day, left.stream));
      assert.equal(survivor.raw, true);
      assert.equal(survivor.coverage, 'complete');
      assert.equal(JSON.stringify([left.key, left.stream, survivor.state]), preserved);
      assert.throws(() => apply(file, { ...steps[2], now: day }), /expired/);
    });
  }
}

// Simulate a later owner-approved assignment after the deletion fence.
// Reuse the local stream label to expose requests that check only that label.
const deletion = { op: 'delete', generation: 1, now: 100 };
const fresh = { ...actor, generation: 2, key: [1, key[1], 'c'.repeat(64)] };
const recreate = { op: 'recreate', generation: 2, actor: fresh, assignment: 42, now: day + 100 };
const freshClose = { ...steps[1], generation: 2, now: recreate.now };
const freshRecord = { ...steps[2], actor: fresh, now: recreate.now };

function deletedWorkspace(t) {
  const file = atCapacity(t, 1000);
  apply(file, declare(left));
  assert.equal(inspect(file).slots, 1000);
  apply(file, deletion);
  const empty = inspect(file, recreate.now);
  assert.equal(empty.deleted, true);
  assert.equal(empty.slots, 0);
  assert.equal(empty.fenced, false);
  return file;
}

for (const point of ['before', 'after']) {
  test(`crash ${point} recreation commit leaves capacity recoverable`, (t) => {
    const file = deletedWorkspace(t);
    const before = inspect(file, recreate.now);
    interrupt(file, recreate, point);
    const recovered = inspect(file, recreate.now);
    if (point === 'before') assert.deepEqual(recovered, before);
    apply(file, recreate);
    const ready = inspect(file, recreate.now);
    if (point === 'after') assert.deepEqual(ready, recovered);
    assert.equal(ready.deleted, false);
    assert.equal(ready.generation, 2);
    assert.equal(ready.assignment, 42);
    assert.deepEqual(ready.actor, fresh);
    assert.equal(ready.slots, 0);
    assert.equal(ready.state, null);
    assert.equal(ready.closed, false);
    assert.throws(() => apply(file, steps[0]), /stale/);
    apply(file, declare(fresh));
    apply(file, freshClose);
    assert.equal(apply(file, freshRecord), JSON.stringify([fresh.key, fresh.stream, states[2]]));
    assert.equal(inspect(file, recreate.now).slots, 1);
  });
}

test('stale producer and lifecycle requests cannot affect a replacement stream', (t) => {
  const file = deletedWorkspace(t);
  assert.throws(() => apply(file, { ...recreate, actor }), /stale/);
  apply(file, recreate);
  const ready = inspect(file, recreate.now);
  for (const step of [steps[0], { op: 'event', actor, sequence: 3 }, steps[1],
    { op: 'restart', generation: 1 }, declare({ ...fresh, generation: 1 })]) {
    assert.throws(() => apply(file, { ...step, now: recreate.now }), /stale/);
    assert.deepEqual(inspect(file, recreate.now), ready);
  }
  apply(file, declare(fresh));
  apply(file, freshClose);
  const issued = apply(file, freshRecord);
  const recorded = inspect(file, recreate.now);
  for (const op of ['expire', 'evict', 'restart']) {
    assert.throws(() => apply(file, { op, generation: 1, now: recreate.now }), /stale/);
  }
  assert.throws(() => apply(file, { ...steps[2], now: recreate.now }), /stale/);
  for (const op of ['clear', 'delete']) apply(file, { op, generation: 1, now: recreate.now });
  apply(file, recreate);
  assert.deepEqual(inspect(file, recreate.now), recorded);
  assert.equal(apply(file, { ...freshRecord, now: recreate.now + day - 1 }), issued);
  assert.throws(() => apply(file, { ...freshRecord, now: recreate.now + day }), /expired/);
});

test('a queued deletion retry cannot revoke a recreated workspace', (t) => {
  const file = deletedWorkspace(t);
  contend(file, recreate, { ...deletion, now: recreate.now }, (_, retry) => retry());
  apply(file, declare(fresh));
  assert.equal(inspect(file, recreate.now).slots, 1);
  apply(file, { ...deletion, generation: 2, now: recreate.now });
  assert.throws(() => apply(file, recreate), /stale/);
  const empty = inspect(file, recreate.now);
  assert.equal(empty.deleted, true);
  assert.equal(empty.generation, 3);
  assert.equal(empty.slots, 0);
});

test('all 1,000 slots can be reused without reviving an old assignment', (t) => {
  const file = deletedWorkspace(t);
  apply(file, recreate);
  apply(file, declare(fresh));
  apply(file, freshClose);
  const issued = apply(file, freshRecord);
  fillToLastSlot(file, 1000, 2);
  assert.throws(() => apply(file, declare(left)), /stale/);
  apply(file, declare({ ...left, generation: 2 }));
  assert.throws(() => apply(file, declare({ ...right, generation: 2 })), /evidence_capacity/);
  assert.equal(inspect(file, recreate.now).slots, 1000);
  assert.equal(apply(file, freshRecord), issued);
});

test('replacement evidence expires relative to its own terminal transition', (t) => {
  const file = fixture(t, 3);
  apply(file, deletion);
  apply(file, recreate);
  assert.throws(() => apply(file, { ...recreate, assignment: 43 }), /conflict/);
  apply(file, declare(fresh));
  apply(file, freshClose);
  apply(file, freshRecord);
  const deadline = recreate.now + 30 * day;
  const expiry = { op: 'expire', generation: 2 };
  apply(file, { ...expiry, now: deadline - 1 });
  assert.equal(inspect(file, deadline - 1).coverage, 'complete');
  assert.equal(inspect(file, deadline).coverage, 'unknown');
  apply(file, { ...expiry, now: deadline });
  assert.equal(inspect(file, deadline).slots, 0);
});

// One test owner survives file replacement. A retry names a generation,
// never supplies its own lifecycle state or deletion deadline.
function replacementOwner(file) {
  let marker;
  return {
    remove() {
      const { deleted, generation, fenceUntil } = inspect(file);
      if (!deleted) throw Error('not deleted');
      assert.deepEqual(readdirSync(dirname(file)).sort(), ['fixture.db', 'fixture.db.guard']);
      marker = { generation, fenceUntil };
      unlinkSync(file);
    },
    restore(expected, checkpoint) {
      if (expected !== marker?.generation) throw Error('stale recovery');
      restore(file, marker, checkpoint);
    },
  };
}

test('ordinary retries cannot create a missing workspace', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  replacementOwner(file).remove();
  for (const step of [...steps, deletion, recreate]) {
    assert.throws(() => apply(file, step), /ENOENT/);
    assert.equal(existsSync(file), false);
  }
});

for (const point of ['before', 'after']) {
  test(`interruption ${point} publishing a replacement file preserves deletion`, t => {
    const file = fixture(t, 3);
    apply(file, deletion);
    const empty = inspect(file, deletion.now);
    assert.equal(empty.deleted, true);
    assert.equal(empty.generation, 2);
    assert.equal(empty.fenceUntil, recreate.now);
    const owner = replacementOwner(file);
    owner.remove();
    assert.throws(() => restore(file, undefined), /marker/);
    assert.throws(() => restore(file, { generation: 1, fenceUntil: recreate.now }), /marker/);
    assert.throws(() => restore(file, { generation: 2, fenceUntil: 0 }), /marker/);
    assert.throws(() => owner.restore(2, position => {
      if (position === point) throw Error('interrupted');
    }), /interrupted/);
    assert.equal(existsSync(file), point === 'after');
    if (point === 'before') owner.restore(2);
    assert.deepEqual(inspect(file, deletion.now), empty);
    assert.throws(() => apply(file, { ...recreate, now: recreate.now - 1 }), /fenced/);
    assert.deepEqual(inspect(file, deletion.now), empty);

    apply(file, recreate);
    for (const step of steps) assert.throws(() => apply(file, step), /stale/);
    apply(file, declare(fresh));
    apply(file, freshClose);
    const issued = apply(file, freshRecord);
    assert.equal(issued, JSON.stringify([fresh.key, fresh.stream, states[2]]));
    const recorded = inspect(file, recreate.now);
    assert.throws(() => owner.restore(2), /EEXIST/);
    apply(file, deletion);
    assert.deepEqual(inspect(file, recreate.now), recorded);
    assert.equal(apply(file, freshRecord), issued);
  });
}

test('recovery from the previous deletion cannot publish after a second removal', t => {
  const file = fixture(t, 3);
  const owner = replacementOwner(file);
  assert.throws(() => owner.remove(), /not deleted/);
  apply(file, deletion);
  owner.remove();
  owner.restore(2);
  apply(file, recreate);
  apply(file, { op: 'delete', generation: 2, now: recreate.now });
  owner.remove();
  assert.throws(() => owner.restore(2), /stale/);
  assert.equal(existsSync(file), false);
  owner.restore(3);
  const restored = inspect(file, recreate.now);
  assert.equal(restored.generation, 3);
  assert.equal(restored.fenceUntil, recreate.now + day);
  assert.throws(() => apply(file, recreate), /stale/);
  assert.deepEqual(inspect(file, recreate.now), restored);
});

function loseOwner(file) {
  runChild(file, `
    model.retainDeletion('fixture.db', () => {
      unlinkSync('fixture.db');
      checkpoint('removed');
    });
  `, 'removed');
  assert.deepEqual(readdirSync(dirname(file)).sort(), ['fixture.db.guard', 'fixture.db.owner']);
}

test('fresh processes recover the deletion deadline and consume the marker once', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  loseOwner(file);
  const recover = "model.recoverDeletion('fixture.db', 2, checkpoint)";
  runChild(file, recover, 'published');
  const empty = inspect(file, deletion.now);
  assert.equal(empty.generation, 2);
  assert.equal(empty.deleted, true);
  assert.equal(empty.fenceUntil, recreate.now);
  assert.equal(empty.slots, 0);
  assert.equal(empty.actor, null);
  runChild(file, recover);
  assert.deepEqual(inspect(file, deletion.now), empty);
  assert.deepEqual(readdirSync(dirname(file)).sort(), ['fixture.db', 'fixture.db.guard']);
  assert.throws(() => apply(file, { ...recreate, now: recreate.now - 1 }), /fenced/);
  apply(file, recreate);
  apply(file, declare(fresh));
  apply(file, freshClose);
  const issued = apply(file, freshRecord);
  assert.throws(() => recoverDeletion(file, 2), /ENOENT/);
  assert.equal(apply(file, freshRecord), issued);

  apply(file, { op: 'delete', generation: 2, now: recreate.now });
  loseOwner(file);
  assert.throws(() => recoverDeletion(file, 2), /stale/);
  assert.equal(existsSync(file), false);
  runChild(file, "model.recoverDeletion('fixture.db', 3)");
  assert.equal(inspect(file).fenceUntil, recreate.now + day);
  assert.throws(() => apply(file, recreate), /stale/);
});

test('missing or damaged owner state cannot initialize an absent database', t => {
  const file = fixture(t, 3);
  assert.throws(() => retainDeletion(file), /not deleted/);
  apply(file, deletion);
  loseOwner(file);
  const path = file + '.owner';
  const saved = readFileSync(path, 'utf8');
  const changed = saved.replace(String(recreate.now), String(recreate.now - 1));
  assert.notEqual(changed, saved);
  for (const damaged of [saved.slice(0, -1), changed]) {
    writeFileSync(path, damaged);
    assert.throws(() => recoverDeletion(file, 2), /invalid deletion marker/);
    assert.equal(existsSync(file), false);
  }
  unlinkSync(path);
  assert.throws(() => recoverDeletion(file, 2), /ENOENT/);
  assert.equal(existsSync(file), false);
});

test('an unconsumed marker cannot overwrite an active successor', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  retainDeletion(file);
  apply(file, recreate);
  apply(file, declare(fresh));
  const active = inspect(file, recreate.now);
  assert.throws(() => recoverDeletion(file, 2), /conflict/);
  assert.deepEqual(inspect(file, recreate.now), active);
});

test('a later deletion cannot be mistaken for an interrupted publication', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  retainDeletion(file);
  apply(file, recreate);
  apply(file, { op: 'delete', generation: 2, now: recreate.now });
  const later = inspect(file);
  assert.throws(() => retainDeletion(file), /EEXIST/);
  assert.throws(() => recoverDeletion(file, 2), /conflict/);
  assert.deepEqual(inspect(file), later);
  assert.equal(existsSync(file + '.owner'), true);
});

function expectBusyOwner(file) {
  runChild(file, `
    import assert from 'node:assert/strict';
    const busy = { errcode: 5 }; // SQLITE_BUSY
    assert.throws(() => model.recoverDeletion('fixture.db', 2), busy);
    assert.throws(() => model.retainDeletion('fixture.db'), busy);
  `);
}

test('a competing owner cannot consume the record before removal', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  retainDeletion(file, () => {
    expectBusyOwner(file);
    unlinkSync(file);
  });
  assert.equal(existsSync(file), false);
  recoverDeletion(file, 2);
  assert.equal(inspect(file).generation, 2);
});

for (const point of ['validated', 'published']) {
  test(`competing recovery during ${point} cannot consume the owner record`, t => {
    const file = fixture(t, 3);
    apply(file, deletion);
    loseOwner(file);
    const pending = readFileSync(file + '.owner');
    let contested = false;
    recoverDeletion(file, 2, position => {
      if (position !== point) return;
      contested = true;
      // Hold the first owner at an exact boundary while another process runs.
      expectBusyOwner(file);
      assert.deepEqual(readFileSync(file + '.owner'), pending);
      assert.equal(existsSync(file), point === 'published');
    });
    assert.equal(contested, true);
    assert.equal(existsSync(file + '.owner'), false);
    const restored = inspect(file);
    assert.equal(restored.deleted, true);
    assert.equal(restored.generation, 2);
    assert.equal(restored.fenceUntil, recreate.now);
    apply(file, recreate);
    apply(file, declare(fresh));
    const successor = inspect(file);
    assert.throws(() => recoverDeletion(file, 2), /ENOENT/);
    assert.deepEqual(inspect(file), successor);
    apply(file, { op: 'delete', generation: 2, now: recreate.now });
    loseOwner(file);
    assert.throws(() => recoverDeletion(file, 2), /stale/);
    runChild(file, "model.recoverDeletion('fixture.db', 3)");
    assert.equal(inspect(file).generation, 3);
  });
}

test('owner death releases recovery before publication', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  loseOwner(file);
  runChild(file, "model.recoverDeletion('fixture.db', 2, checkpoint)", 'validated');
  assert.equal(existsSync(file), false);
  recoverDeletion(file, 2);
  assert.equal(inspect(file).fenceUntil, recreate.now);
});

for (const outcome of ['commit', 'rollback']) {
  test(`workspace writer keeps the file until close after ${outcome}`, t => {
    const file = fixture(t, 2);
    reopen(file, writer => {
      const write = () => transition(writer, steps[2], point => {
        if (point !== 'before') return;
        assert.throws(() => apply(file, deletion), { errcode: 5 });
        expectBusyOwner(file);
        if (outcome === 'rollback') throw Error('rollback requested');
      });
      if (outcome === 'rollback') assert.throws(write, /rollback requested/);
      else assert.equal(write(), receipt);
      assert.deepEqual(inspect(file).state, states[outcome === 'commit' ? 2 : 1]);

      // Logical deletion may commit while the first connection remains open.
      apply(file, deletion);
      assert.throws(() => transition(writer, steps[2]), /stale/);
      expectBusyOwner(file);
      assert.equal(existsSync(file + '.owner'), false);
      assert.equal(snapshot(writer).deleted, true);
    });
    loseOwner(file);
    recoverDeletion(file, 2);
    assert.equal(inspect(file).fenceUntil, recreate.now);
    apply(file, recreate);
    assert.throws(() => apply(file, steps[2]), /stale/);
    assert.equal(inspect(file).slots, 0);
  });
}

for (const point of ['before', 'after']) {
  test(`writer death ${point} deletion commit permits safe removal retry`, t => {
    const file = fixture(t, 3);
    interrupt(file, deletion, point);
    if (point === 'before') {
      assert.throws(() => retainDeletion(file), /not deleted/);
      assert.equal(apply(file, steps[2]), receipt);
    }
    apply(file, { ...deletion, now: 200 });
    loseOwner(file);
    recoverDeletion(file, 2);
    const restored = inspect(file);
    assert.equal(restored.generation, 2);
    assert.equal(restored.fenceUntil, day + (point === 'before' ? 200 : 100));
    assert.equal(restored.slots, 0);
  });
}

test('removal and recovery block new writer admission', t => {
  const file = fixture(t, 3);
  apply(file, deletion);
  const tryWriter = () => runChild(file, `
    import assert from 'node:assert/strict';
    assert.throws(() => model.withWorkspace('fixture.db', () => {}), { errcode: 5 });
  `);
  retainDeletion(file, () => {
    tryWriter();
    unlinkSync(file);
  });
  recoverDeletion(file, 2, tryWriter);
  apply(file, recreate);
  apply(file, declare(fresh));
  assert.equal(inspect(file).slots, 1);
});

for (const point of ['before', 'after']) {
  test(`two writers survive interruption ${point} deletion commit`, t => {
    const file = fixture(t, 2);
    const retry = { ...deletion, now: 200 };
    const deadline = day + (point === 'before' ? retry.now : deletion.now);
    reopen(file, first => {
      reopen(file, second => {
        provision(second, left, 2);
        const other = declare(left);
        transition(first, steps[2], position => {
          if (position === 'before') {
            assert.throws(() => transition(second, other), { errcode: 5 });
          }
        });
        transition(second, other);
        const both = db => [snapshot(db), snapshot(db, 0, left.stream)];
        const original = both(first);
        assert.equal(original[0].slots, 2);
        assert.deepEqual(original[0].state, states[2]);
        assert.deepEqual(original[1].state, states[0]);

        interrupt(file, deletion, point);
        const recovered = both(second);
        assert.deepEqual(both(first), recovered);
        if (point === 'before') {
          assert.deepEqual(recovered, original);
          assert.equal(transition(first, steps[2]), receipt);
          transition(second, other);
        } else {
          assert.ok(recovered.every(row => row.deleted && row.slots === 0));
        }

        transition(second, retry);
        transition(first, { ...retry, now: 300 });
        assert.throws(() => transition(first, steps[2]), /stale/);
        assert.throws(() => transition(second, other), /stale/);
        const deleted = both(first);
        assert.deepEqual(both(second), deleted);
        for (const row of deleted) {
          assert.equal(row.generation, 2);
          assert.equal(row.fenceUntil, deadline);
          assert.equal(row.actor, null);
          assert.equal(row.raw, false);
          assert.equal(row.slots, 0);
        }
        expectBusyOwner(file);
      });
      // Closing one connection must leave the other connection protected.
      expectBusyOwner(file);
      assert.equal(existsSync(file + '.owner'), false);
      assert.equal(snapshot(first).deleted, true);
    });
    loseOwner(file);
    recoverDeletion(file, 2);
    assert.equal(inspect(file).fenceUntil, deadline);
    apply(file, { ...recreate, now: deadline });
    assert.throws(() => apply(file, steps[2]), /stale/);
    assert.throws(() => apply(file, declare(left)), /stale/);
    apply(file, declare(fresh));
    assert.equal(inspect(file, deadline).slots, 1);
  });
}

for (const point of ['before', 'after']) {
  test(`surviving writer continues after peer dies ${point} receipt commit`, t => {
    const file = fixture(t, 2);
    reopen(file, survivor => {
      provision(survivor, left, 2);
      transition(survivor, declare(left));
      const own = () => snapshot(survivor, 0, left.stream);
      const pending = own();
      const peer = snapshot(survivor);

      // Keep this exact connection through the crash, retry and deletion.
      interrupt(file, steps[2], point);
      assert.deepEqual(own(), pending);
      const recovered = snapshot(survivor);
      if (point === 'before') assert.deepEqual(recovered, peer);
      else {
        assert.deepEqual(recovered.state, states[2]);
        assert.equal(recovered.revision, 3);
      }

      transition(survivor, { ...steps[1], stream: left.stream });
      const record = { ...steps[2], actor: left };
      const issued = transition(survivor, record);
      assert.equal(issued, JSON.stringify([left.key, left.stream, states[2]]));
      assert.deepEqual(snapshot(survivor), recovered);
      const finished = own();
      assert.equal(transition(survivor, steps[2]), receipt);
      const saved = snapshot(survivor);
      assert.equal(saved.revision, 3);
      assert.equal(saved.slots, 2);
      assert.equal(transition(survivor, steps[2]), receipt);
      assert.deepEqual(snapshot(survivor), saved);
      assert.deepEqual(own(), finished);

      apply(file, deletion);
      assert.throws(() => transition(survivor, record), /stale/);
      expectBusyOwner(file);
    });
    loseOwner(file);
    recoverDeletion(file, 2);
    const restored = inspect(file);
    assert.equal(restored.deleted, true);
    assert.equal(restored.slots, 0);
    assert.equal(restored.fenceUntil, recreate.now);
  });
}

for (const peer of ['before', 'after']) {
  for (const replay of ['before', 'after']) {
    test(`peer dies ${peer} receipt commit, survivor dies ${replay} replay commit`, t => {
      const file = fixture(t, 2);
      const own = { ...steps[2], actor: left };
      const ownReceipt = JSON.stringify([left.key, left.stream, states[2]]);
      // The survivor opens first and never reconnects between the two crashes.
      runChild(file, `
        import { interrupt } from ${JSON.stringify(new URL('./writer-process.mjs', import.meta.url).href)};
        model.withWorkspace('fixture.db', db => {
          model.provision(db, ${JSON.stringify(left)}, 2);
          model.transition(db, ${JSON.stringify(declare(left))});
          const request = ${JSON.stringify(steps[2])};
          interrupt('fixture.db', request, '${peer}');
          model.transition(db, ${JSON.stringify({ ...steps[1], stream: left.stream })});
          model.transition(db, ${JSON.stringify(own)});
          model.transition(db, request, checkpoint);
        });
      `, replay);

      const committed = peer === 'after' || replay === 'after';
      const recovered = inspect(file);
      assert.deepEqual(recovered.state, states[committed ? 2 : 1]);
      assert.equal(recovered.revision, committed ? 3 : 2);
      assert.equal(recovered.slots, 2);
      reopen(file, db => {
        const survivor = snapshot(db, 0, left.stream);
        assert.deepEqual(survivor.state, states[2]);
        assert.equal(survivor.revision, 3);
        assert.equal(transition(db, steps[2]), receipt);
        const saved = snapshot(db);
        if (committed) assert.deepEqual(saved, recovered);
        assert.equal(saved.revision, 3);
        assert.equal(saved.slots, 2);
        assert.equal(transition(db, own), ownReceipt);
        assert.equal(transition(db, steps[2]), receipt);
        assert.deepEqual(snapshot(db), saved);
        assert.deepEqual(snapshot(db, 0, left.stream), survivor);
      });

      apply(file, deletion);
      retainDeletion(file, () => unlinkSync(file));
      recoverDeletion(file, 2);
      assert.equal(inspect(file).slots, 0);
    });
  }
}
