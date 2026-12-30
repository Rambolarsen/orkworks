// Offline test double only. No harness, provider, launch API or persistent state.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { applyCaptured, emptyCapturedState } from './r2-report-components.mjs';
import { canonical } from './report-publication-components.mjs';

const name = 'challenge.txt';
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const supported = ['linux', 'darwin'].includes(process.platform);
const binding = Object.freeze({ assignment: 1, revision: 1, generation: 1 });
// Supplied counters for the normal research trace immediately after spawn.
const afterSpawn = Object.freeze({ runVersion: 10, taskVersion: 7 });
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
  assert.throws(() => run.context(), denied);
  assert.equal(launches.length, 0);
  assert.deepEqual(run.state(), { version: 0, cursor: 0 });
});

test('unsupported platform fails closed before launch', t => {
  const { run, launches } = fixture(t, binding, undefined, false);
  assert.throws(() => run.start(true), denied);
  assert.equal(launches.length, 0);
});

const posix = (title, fn) => test(title, { skip: !supported }, fn);

// Synthetic assignment and revision labels. No Git or retained-source admission.
function profileFor(plan) {
  return {
    stream: {
      workspaceId: 'workspace', runId: 'run', planId: 'plan', planRevision: plan.revision,
      taskId: 'challenge', reservationId: 'reservation-' + plan.assignment,
      childSessionId: 'child-' + plan.assignment,
      configurationDigest: digest(canonical({ root: plan.root, digest: plan.digest })),
    },
    lineage: {
      sidecarGeneration: digest('sidecar'),
      launchGeneration: digest('launch-' + plan.generation),
    },
    questionIds: ['value'],
  };
}

function reference(plan) {
  return {
    kind: 'file', id: 'challenge', path: name, revision: 'fixture-base',
    location: 'bytes:0-33', excerptDigest: plan.digest,
  };
}

function submission(plan, { taskVersion }, answer, changes = {}) {
  const { stream, lineage, questionIds } = profileFor(plan);
  const { workspaceId, ...assignment } = stream;
  const body = {
    schemaVersion: 1, reportId: 'original', reportVersion: 1, ...assignment, ...lineage,
    questionIds,
    findings: [{ questionIds, answer, evidenceReferenceIds: ['challenge'], classification: 'established' }],
    evidenceReferences: [reference(plan)], uncertainties: [], blockers: [], limitations: [],
    recommendations: [], author: { kind: 'child' }, ...changes,
  };
  const contentDigest = digest('orkworks.research-report.v1\n' + canonical(body));
  return {
    schemaVersion: 1, operation: 'submitResearchReport', stream,
    expectedTaskVersion: taskVersion, expectedRunVersion: null, expectedReportHead: null,
    report: { ...body, contentDigest },
  };
}

function completionFor({ stream, report }) {
  const { workspaceId, runId, planId, planRevision } = stream;
  const { reportId, reportVersion, sidecarGeneration, launchGeneration, contentDigest } = report;
  const run = { workspaceId, runId };
  const researchPlan = { ...run, planId, planRevision, planDefinitionDigest: digest('plan-definition') };
  const input = { ...run, preparationRevision: 3, inputRevision: 3, inputDigest: '18'.repeat(32) };
  const summary = {
    schemaVersion: 1, run, researchPlan, input, summaryVersion: 1,
    producer: {
      ...run, kind: 'parent', sessionId: 'parent-1', sidecarGeneration,
      launchGeneration: digest('parent-launch'), attachmentDigest: digest('parent-attachment'),
    },
    findings: ['The child answered the assigned question.'],
    uncertainties: [], assignmentChoices: [], reviewReferences: [],
    reportReferences: [{
      schemaVersion: 1, sourceKind: 'research-report',
      reportIdentity: { ...stream, reportId, reportVersion, sidecarGeneration, launchGeneration },
      sizeBytes: Buffer.byteLength(canonical(report)), contentDigest,
    }],
  };
  const summaryDigest = digest('orkworks.research-summary.v1\n' + canonical(summary));
  return {
    publication: { schemaVersion: 1, expectedRunVersion: 13, summary },
    finish: {
      schemaVersion: 1, kind: 'finish-research', run, input, researchPlan, sidecarGeneration,
      decisionId: 'finish-1', disposition: 'research-only', expectedRunVersion: 14,
      reviewContextId: digest('shown-finish'), summary: { ...run, summaryVersion: 1, summaryDigest },
    },
  };
}

test('the private Rust trial uses the same report, receipt, parent result, summary and finish', () => {
  const answer = '0123456789abcdef0123456789abcdef';
  const plan = { ...binding, root: 'fixture', digest: digest(answer + '\n') };
  const submitted = submission(plan, afterSpawn, answer);
  const bytes = canonical(submitted);
  const fixture = new URL('./fixtures/research-file-request.json', import.meta.url);
  assert.deepEqual(fs.readFileSync(fixture, 'utf8').split(/\r?\n/), [bytes, '']);

  const captures = [{ reference: reference(plan), bytesBase64: Buffer.from(answer + '\n').toString('base64') }];
  const profile = { ...profileFor(plan), captures };
  const state = emptyCapturedState([profile]);
  state.runVersion = afterSpawn.runVersion;
  state.taskVersions[0].version = afterSpawn.taskVersion;
  const { acceptedHead } = applyCaptured(state, submitted, profile);
  const receipt = new URL('./fixtures/research-file-receipt.json', import.meta.url);
  assert.deepEqual(fs.readFileSync(receipt, 'utf8').split(/\r?\n/), [canonical({ schemaVersion: 1, acceptedHead }), '']);

  const { workspaceId, runId, planId, planRevision, taskId, reservationId, childSessionId } = submitted.stream;
  const task = { workspaceId, runId, planId, planRevision, taskId };
  const result = canonical({
    schemaVersion: 1, task, childSessionId,
    reservation: { task, reservationId, reservationDigest: digest('reservation-source-1') },
    expectedTaskVersion: afterSpawn.taskVersion + 1,
    outcome: 'completed', summary: submitted.report.findings[0].answer,
  });
  const returned = new URL('./fixtures/research-file-result.json', import.meta.url);
  assert.deepEqual(fs.readFileSync(returned, 'utf8').split(/\r?\n/), [result, '']);

  const completion = new URL('./fixtures/research-file-completion.json', import.meta.url);
  assert.deepEqual(fs.readFileSync(completion, 'utf8').split(/\r?\n/), [canonical(completionFor(submitted)), '']);
});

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
    const context = run.context();
    assert.equal(context.taskVersion, 7);
    assert.throws(() => run.accept(submission(plan, context, bytes.trim())), denied);
    const answer = read();
    assert.ok(answer === bytes.trim());
    const request = submission(plan, context, answer);
    for (const key of Object.keys(plan)) {
      const wrongPlan = { ...plan, [key]: null };
      assert.throws(() => run.accept(submission(wrongPlan, context, answer)), denied);
    }
    assert.throws(() => run.accept(submission(plan, context, '0'.repeat(33))), denied);
    if (stale) {
      assert.throws(() => run.accept(stale), denied);
      // Even the correct new answer cannot revive the old launch generation.
      for (const reportId of [stale.report.reportId, 'retry']) {
        const launchGeneration = stale.report.launchGeneration;
        const replay = submission(plan, context, answer, { reportId, launchGeneration });
        assert.throws(() => run.accept(replay), denied);
      }
    }
    assert.deepEqual(run.state(), { version: 0, cursor: 0 });
    const receipt = run.accept(request);
    const acceptedHead = { reportId: 'original', reportVersion: 1, contentDigest: request.report.contentDigest };
    assert.ok(receipt === canonical({ schemaVersion: 1, acceptedHead }));
    assert.ok(!receipt.includes(answer));
    assert.deepEqual(run.accept(structuredClone(request)), receipt);
    assert.throws(() => run.accept({ ...request, limitations: ['Changed'] }), denied);
    assert.throws(() => run.accept(submission(plan, context, answer, { limitations: ['Changed'] })), denied);
    assert.throws(read, denied);
    if (stale) assert.throws(() => run.accept(stale), denied);
    assert.throws(() => run.accept(submission(plan, context, answer, { reportId: 'other' })), denied);
    assert.deepEqual(run.state(), { version: 1, cursor: 1 });
    assert.deepEqual(run.context(), context);
    stale = request;
  }
});

posix('the report identifier cannot echo the answer into a child receipt', t => {
  const { plan, run } = fixture(t);
  const answer = run.start(true)();
  for (const reportId of [answer, 'id-' + answer.toUpperCase() + '-1']) {
    const request = submission(plan, run.context(), answer, { reportId });
    assert.throws(() => run.accept(request), denied);
    assert.deepEqual(run.state(), { version: 0, cursor: 0 });
  }
  const reportId = 'r'.repeat(128);
  const request = submission(plan, run.context(), answer, { reportId });
  const body = run.accept(request);
  assert.equal(Buffer.byteLength(body), 279);
  assert.ok(JSON.parse(body).acceptedHead.reportId === reportId);
  assert.ok(run.accept(request) === body);
  assert.deepEqual(run.state(), { version: 1, cursor: 1 });
});

posix('a valid answer cannot replace current report authority or evidence', t => {
  const { plan, run } = fixture(t);
  const read = run.start(true);
  const answer = read();
  const context = run.context();
  const request = submission(plan, context, answer);
  const otherFile = { ...reference(plan), path: 'other.txt' };
  const unverified = { ...request.report.findings[0], classification: 'unverified' };
  for (const changed of [
    { ...request, expectedTaskVersion: 2 },
    { ...request, report: { ...request.report, contentDigest: digest('wrong') } },
    submission(plan, context, answer, { sidecarGeneration: digest('prior') }),
    submission(plan, context, answer, { evidenceReferences: [otherFile] }),
    submission(plan, context, answer, { findings: [unverified] }),
    submission(plan, context, answer, { findings: [] }),
    submission(plan, context, answer, { author: { kind: 'user' } }),
  ]) {
    assert.throws(() => run.accept(changed), denied);
    assert.deepEqual(run.state(), { version: 0, cursor: 0 });
  }
  const receipt = run.accept(request);
  assert.throws(() => run.accept({ ...request, expectedTaskVersion: 2 }), denied);
  const reordered = Object.fromEntries(Object.entries(request).reverse());
  assert.deepEqual(run.accept(reordered), receipt);
  assert.deepEqual(run.state(), { version: 1, cursor: 1 });
});

posix('readiness before publication requires the newer live task version', t => {
  const { plan, run } = fixture(t);
  const read = run.start(true, { runVersion: 11, taskVersion: 8 });
  const request = submission(plan, run.context(), read());
  assert.equal(request.expectedTaskVersion, 8);
  for (const expectedTaskVersion of [1, 2, 7]) {
    assert.throws(() => run.accept({ ...request, expectedTaskVersion }), denied);
    assert.deepEqual(run.state(), { version: 0, cursor: 0 });
  }
  run.accept(request);
  assert.equal(run.context().taskVersion, 8);
  assert.deepEqual(run.state(), { version: 1, cursor: 1 });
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

  posix('reject ' + kind + ' between read and first report', t => {
    const f = fixture(t);
    const read = f.run.start(true);
    const request = submission(f.plan, f.run.context(), read());
    change(f);
    assert.throws(() => f.run.accept(request), denied);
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
      return line;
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
  const profile = profileFor(plan);
  let reports = emptyCapturedState([profile]);
  let started = false;
  let line;
  let cursor = 0;
  return {
    state: () => ({ version: reports.heads[0]?.head.reportVersion ?? 0, cursor }),
    context() {
      requireValid(started);
      return { taskVersion: reports.taskVersions[0].version };
    },
    start(approved, current = afterSpawn) {
      requireValid(approved === true && allowRead && supported && !started);
      reports.runVersion = current.runVersion;
      reports.taskVersions[0].version = current.taskVersion;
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
        requireValid(args.length === 0 && reports.heads.length === 0);
        line = readChallenge(plan, directory, original);
        return line.toString('ascii', 0, 32);
      };
    },
    accept(request) {
      requireValid(line && request?.operation === 'submitResearchReport');
      const report = request.report;
      requireValid(report?.reportVersion === 1 && Array.isArray(report.findings));
      requireValid(report.findings.length === 1);
      const [finding] = report.findings;
      requireValid(finding?.classification === 'established');
      requireValid(finding.answer === line.toString('ascii', 0, 32));
      // Supply the original read independently of the submitted answer. The
      // report checker validates the assignment and evidence before retry lookup.
      const captures = [{ reference: reference(plan), bytesBase64: line.toString('base64') }];
      try {
        const result = applyCaptured(reports, request, { ...profile, captures });
        const receipt = canonical({ schemaVersion: 1, acceptedHead: result.acceptedHead });
        requireValid(!receipt.toLowerCase().includes(finding.answer));
        if (result.kind === 'accepted') {
          // Recheck both held identities and all bytes before publishing.
          // Exact retries only look up the original receipt.
          requireValid(readChallenge(plan, directory, original).equals(line));
          cursor++;
        }
        reports = result.state;
        return receipt;
      } catch (error) {
        // Assertion diffs can contain the generated answer and source bytes.
        if (error.code !== 'ERR_ASSERTION') throw error;
        throw new Error('denied');
      }
    },
  };
}
