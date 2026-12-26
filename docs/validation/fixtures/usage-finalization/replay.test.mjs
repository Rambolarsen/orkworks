import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { open, transition, snapshot } from './model.mjs';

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
  { op: 'close', nonce: 'nonce' },
  { op: 'record', payload, actor },
];

function fixture(t, count = 0) {
  const dir = mkdtempSync(join(tmpdir(), 'usage-replay-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, 'fixture.db');
  open(file, actor).close();
  for (const step of steps.slice(0, count)) apply(file, step);
  return file;
}

function reopen(file, fn) {
  const db = open(file);
  try {
    return fn(db);
  } finally {
    db.close();
  }
}

const apply = (file, step) => reopen(file, db => transition(db, step));
const inspect = file => reopen(file, db => {
  assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check, 'ok');
  return snapshot(db);
});

function interrupt(file, step, point) {
  const child = spawnSync(process.execPath, ['--input-type=module', '-'], {
    cwd: dirname(file),
    input: `import { writeSync } from 'node:fs';
      import { open, transition } from ${JSON.stringify(new URL('./model.mjs', import.meta.url).href)};
      transition(open('fixture.db'), ${JSON.stringify(step)}, (position) => {
        if (position === '${point}') {
          writeSync(1, position);
          process.kill(process.pid, 'SIGKILL');
        }
      });`,
    encoding: 'utf8', timeout: 15000,
  });
  assert.ifError(child.error);
  assert.equal(child.stdout, point, child.stderr);
  if (process.platform === 'win32') assert.notEqual(child.status, 0);
  else assert.equal(child.signal, 'SIGKILL', child.stderr);
}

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
  apply(file, { op: 'restart' });
  assert.equal(apply(file, steps[1]), null);
  assert.throws(() => apply(file, steps[2]), /stale/);
  const replacement = { ...actor, stream: 'replacement' };
  assert.throws(() => apply(file, { ...steps[2], actor: replacement }), /stale/);
  assert.equal(inspect(file).state[4], null);
});
