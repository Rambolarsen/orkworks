// Offline test double only. No harness, provider, launch API or persistent state.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const name = 'challenge.txt';
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const supported = ['linux', 'darwin'].includes(process.platform);
const binding = Object.freeze({ assignment: 1, revision: 1, generation: 1 });
const denied = { message: 'denied' };

function fixture(t, scope = binding, bytes = randomBytes(16).toString('hex') + '\n', allowRead = true) {
  const base = fs.mkdtempSync(join(tmpdir(), 'research-'));
  const root = join(base, 'root');
  t.after(() => {
    fs.rmSync(base, { recursive: true });
    assert.ok(!fs.existsSync(base));
  });
  fs.mkdirSync(root);
  const file = join(root, name);
  fs.writeFileSync(file, bytes, { flag: 'wx', mode: 0o600 });
  const launches = [];
  const plan = Object.freeze({ ...scope, root, digest: digest(bytes) });
  const run = prepare(t, plan, packet => launches.push(packet), allowRead);
  return { run, plan, launches, file, bytes };
}

test('denial issues zero launch requests and grants no reader', t => {
  const { run, launches } = fixture(t);
  assert.throws(() => run.start(false), denied);
  assert.equal(launches.length, 0);
  assert.deepEqual(run.state(), { version: 0, cursor: 0 });
});

test('unsupported platform fails closed before launch', t => {
  const { run, launches } = fixture(t, binding, undefined, false);
  assert.throws(() => run.start(true), denied);
  assert.equal(launches.length, 0);
});

const posix = (title, fn) => test(title, { skip: !supported }, fn);

posix('fresh reads advance once each and a replay cannot advance the next generation', t => {
  const first = fixture(t);
  const second = fixture(t, { ...binding, generation: 2 });
  assert.ok(first.bytes !== second.bytes);
  let stale;
  for (const { run, plan, launches, bytes } of [first, second]) {
    const read = run.start(true);
    assert.equal(launches.length, 1);
    assert.equal(launches[0].tools.length, 4);
    for (const source of [first, second]) {
      assert.ok(!JSON.stringify(launches).includes(source.bytes.trim()));
    }
    assert.throws(() => run.start(true), denied);
    assert.equal(launches.length, 1);
    assert.throws(() => read(name), denied);
    assert.throws(() => read(undefined), denied);
    const report = { ...plan, key: 'original', value: bytes.trim() };
    assert.throws(() => run.accept(report), denied);
    report.value = read();
    assert.ok(report.value === bytes.trim());
    for (const key of Object.keys(plan)) {
      assert.throws(() => run.accept({ ...report, [key]: null }), denied);
    }
    assert.throws(() => run.accept({ ...report, value: '0'.repeat(33) }), denied);
    if (stale) {
      assert.throws(() => run.accept(stale), denied);
      assert.throws(() => run.accept({ ...report, generation: stale.generation }), denied);
      assert.throws(() => run.accept({ ...stale, key: 'retry' }), denied);
    }
    assert.deepEqual(run.state(), { version: 0, cursor: 0 });
    run.accept(report);
    run.accept({ ...report });
    assert.throws(read, denied);
    if (stale) assert.throws(() => run.accept(stale), denied);
    assert.throws(() => run.accept({ ...report, key: 'other' }), denied);
    assert.deepEqual(run.state(), { version: 1, cursor: 1 });
    stale = report;
  }
});

for (const [kind, change] of Object.entries({
  'same-byte replacement': ({ file, bytes }) => {
    fs.renameSync(file, file + '.old');
    fs.writeFileSync(file, bytes);
  },
  'redirected root': ({ plan }) => {
    fs.renameSync(plan.root, plan.root + '.old');
    fs.mkdirSync(plan.root);
    fs.linkSync(join(plan.root + '.old', name), join(plan.root, name));
    fs.unlinkSync(join(plan.root + '.old', name));
  },
  symlink: ({ file }) => {
    fs.renameSync(file, file + '.old');
    fs.symlinkSync(file + '.old', file);
  },
  hardlink: ({ file }) => fs.linkSync(file, file + '.alias'),
  directory: ({ file }) => { fs.unlinkSync(file); fs.mkdirSync(file); },
  'digest mismatch': ({ file, bytes }) => fs.writeFileSync(file, (bytes[0] === '0' ? '1' : '0') + bytes.slice(1)),
})) {
  posix('reject ' + kind + ' after admission', t => {
    const f = fixture(t);
    const read = f.run.start(true);
    change(f);
    const before = process.cwd();
    assert.throws(read, denied);
    assert.equal(process.cwd(), before);
    assert.deepEqual(f.run.state(), { version: 0, cursor: 0 });
  });
}

for (const [kind, bytes] of Object.entries({
  short: '0'.repeat(32), long: '0'.repeat(33) + '\n',
  uppercase: 'A'.repeat(32) + '\n', terminator: 'a'.repeat(32) + ' ',
})) {
  posix('reject even digest-matched malformed content: ' + kind, t => {
    const { run } = fixture(t, binding, bytes);
    assert.throws(run.start(true), denied);
  });
}

function requireValid(condition) {
  if (!condition) throw new Error('denied');
}

function sameObject(a, b) {
  return a.dev === b.dev && a.ino === b.ino;
}

// In this isolated Node test process, chdir pins the directory used by the
// relative open. Keep this section synchronous, with no callbacks or awaits.
function readChallenge(plan, directory, original) {
  const { O_NOFOLLOW, O_RDONLY, O_NONBLOCK } = fs.constants;
  const previous = process.cwd();
  try {
    requireValid(O_NOFOLLOW && O_NONBLOCK);
    requireValid(sameObject(fs.lstatSync(plan.root, { bigint: true }), directory));
    process.chdir(plan.root);
    requireValid(sameObject(fs.statSync('.', { bigint: true }), directory));
    const entry = fs.lstatSync(name, { bigint: true });
    requireValid(entry.isFile() && sameObject(entry, original));
    const fd = fs.openSync(name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
    try {
      const stat = fs.fstatSync(fd, { bigint: true });
      requireValid(sameObject(stat, original) && stat.isFile() && stat.nlink === 1n && stat.size === 33n);
      const bytes = Buffer.alloc(34);
      requireValid(fs.readSync(fd, bytes) === 33);
      const line = bytes.subarray(0, 33);
      requireValid(/^[0-9a-f]{32}\n$/.test(line.toString('latin1')) && digest(line) === plan.digest);
      return line.toString('ascii', 0, 32);
    } finally {
      fs.closeSync(fd);
    }
  } catch {
    throw new Error('denied');
  } finally {
    process.chdir(previous);
  }
}

function prepare(t, plan, launch, allowRead) {
  // Hold both objects from fixture creation so their inode numbers cannot
  // be recycled after unlink. Only the scoped reader consumes the bytes.
  function hold(path, flags) {
    const fd = fs.openSync(path, flags);
    t.after(() => fs.closeSync(fd));
    return fs.fstatSync(fd, { bigint: true });
  }
  const { O_RDONLY, O_DIRECTORY, O_NOFOLLOW } = fs.constants;
  const directory = supported && hold(plan.root, O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
  const original = supported && hold(join(plan.root, name), O_RDONLY | O_NOFOLLOW);
  let started = false;
  let answer;
  let acceptedKey;
  let version = 0;
  let cursor = 0;
  return {
    state: () => ({ version, cursor }),
    start(approved) {
      requireValid(approved === true && allowRead && supported && !started);
      started = true;
      launch({
        plan,
        parent: 'Request one research task and return its reported value.',
        child: 'Read challenge.txt and report the value.',
        tools: [
          'challenge.read',
          'orkworks.research-report.context.read.v1',
          'orkworks.research-report.receipt.read.v1',
          'orkworks.research-report.submit.v1',
        ],
      });
      return (...args) => {
        requireValid(args.length === 0 && version === 0);
        answer = readChallenge(plan, directory, original);
        return answer;
      };
    },
    accept(report) {
      // Validate the current assignment before considering an original-key retry.
      requireValid(Object.keys(plan).every(key => report[key] === plan[key]));
      requireValid(answer !== undefined && report.value === answer);
      requireValid(typeof report.key === 'string' && report.key.length > 0);
      if (version) return requireValid(report.key === acceptedKey);
      acceptedKey = report.key;
      cursor++;
      version++;
    },
  };
}
