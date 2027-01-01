import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, matchesGlob, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parse } from 'yaml';

const root = fileURLToPath(new URL('../../', import.meta.url));
const filters = parse(readFileSync(resolve(root, '.github/ci-paths.yml'), 'utf8'));
const routed = (surface, path) => filters[surface].some(pattern => matchesGlob(path, pattern));

function* rustFiles(directory) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) yield* rustFiles(path);
    else if (entry.name.endsWith('.rs')) yield path;
  }
}

test('Rust embedded inputs outside the crate always trigger Rust validation', () => {
  const external = new Set();
  for (const directory of ['src', 'tests']) {
    for (const file of rustFiles(resolve(root, 'crates/orkworksd', directory))) {
      const source = readFileSync(file, 'utf8');
      for (const match of source.matchAll(/include_(?:str|bytes)!\(\s*"([^"]+)"/g)) {
        const path = relative(root, resolve(dirname(file), match[1]));
        if (!path.startsWith('crates/orkworksd/')) external.add(path);
      }
    }
  }
  assert.ok(external.size > 0, 'must discover real external inputs');
  const missing = [...external].filter(path => !routed('rust', path));
  assert.deepEqual(missing, [], 'external Rust inputs missing from CI routing');
});

test('Rust runtime terminal replay helper triggers Rust validation', () => {
  assert.ok(routed('rust', 'apps/desktop/tests/fixtures/terminalReplayModes.mjs'));
});

test('ordinary documentation skips product suites but behavioral fixtures do not', () => {
  for (const path of ['docs/home.md', 'docs/agents/project-context.md', 'specs/taskmaster.md']) {
    assert.equal(routed('desktop', path), false, path);
    assert.equal(routed('rust', path), false, path);
  }
  assert.ok(routed('rust', 'docs/validation/fixtures/score-directed-readiness-v4-2026-10-31/skipped-tests-sources.json'));
});

test('external URL-based desktop test inputs trigger Desktop validation', () => {
  const directory = resolve(root, 'apps/desktop/tests');
  const external = new Set();
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (!entry.isFile() || !/\.test\.(?:ts|mjs)$/.test(entry.name)) continue;
    const source = readFileSync(resolve(directory, entry.name), 'utf8');
    for (const match of source.matchAll(/new URL\(\s*["'](\.\.?\/[^"']+)["']\s*,\s*import.meta.url/g)) {
      const path = relative(root, resolve(directory, match[1]));
      if (path && !path.startsWith('apps/desktop/')) external.add(path);
    }
  }
  assert.ok(external.size > 0, 'must discover real external inputs');
  assert.deepEqual([...external].filter(path => !routed('desktop', path)), []);
});

test('release workflow changes run the desktop packaging contract tests', () => {
  assert.ok(routed('desktop', '.github/workflows/release.yml'));
});

test('Rust child source parity bridge and its inputs trigger Rust validation', () => {
  for (const path of [
    'scripts/child-source-parity-cases.mjs',
    'docs/validation/child-source-vectors.json',
    'docs/validation/child-source-components.mjs',
    'docs/validation/child-source-components.test.mjs',
    'docs/validation/generate-child-source-vectors.py',
    'docs/validation/root-bootstrap-vectors.json',
    'docs/validation/root-bootstrap-components.mjs',
    'docs/validation/root-preparation-components.mjs',
    'docs/validation/root-preparation-source-components.mjs',
    'docs/validation/hierarchy-summary-components.mjs',
    'docs/validation/r2-report-components.mjs',
  ]) assert.ok(routed('rust', path), path);
});

test('ordinary documentation skips SDK controller and workspace reporting jobs while their real inputs trigger them', () => {
  for (const path of ['docs/home.md', 'docs/agents/project-context.md', 'specs/taskmaster.md']) {
    assert.equal(routed('sdk_controller_fixture', path), false, path);
    assert.equal(routed('workspace_reporting', path), false, path);
  }
  assert.ok(routed('sdk_controller_fixture', 'scripts/qualification/pair-windows-sdk-inventory.test.mjs'));
  assert.ok(routed('workspace_reporting', 'crates/orkworksd/scripts/session-metadata.test.py'));
  assert.ok(routed('workspace_reporting', 'crates/orkworksd/scripts/report-harness-event.ps1'));
  assert.ok(routed('workspace_reporting', 'docs/validation/antigravity-resume-1518-2026-11-27.json'));
  assert.ok(routed('workspace_reporting', 'scripts/verify-repo.sh'));
  assert.ok(routed('workspace_reporting', 'scripts/doc-check.sh'));
  for (const path of ['scripts/finish_pr_public.py', 'scripts/finish_pr_public_test.py']) {
    assert.ok(routed('workspace_reporting', path), path);
  }
});

test('PR text edits validate privacy without replacing native checkpoint results', () => {
  const workflow = parse(readFileSync(resolve(root, '.github/workflows/privacy-review.yml'), 'utf8'));
  const { privacy, route, 'native-checkpoint': native } = workflow.jobs;
  assert.equal(workflow.concurrency, undefined, 'an edit must not cancel the entire run');
  assert.equal(privacy.if, undefined);
  assert.ok(privacy.steps.some(step => step.run === 'python3 -B scripts/privacy_review.py --pr'));
  assert.deepEqual(native.strategy.matrix.os, ['macos-15', 'windows-2022']);
  assert.ok(native.concurrency.group.includes('matrix.os'));
  assert.notEqual(native.concurrency.group, privacy.concurrency.group);
  assert.deepEqual(workflow.on.pull_request.types, ['opened', 'reopened', 'synchronize', 'edited', 'ready_for_review']);
  // This condition uses only property lookups and boolean operators shared with JS.
  const shouldRun = new Function('github', `return Boolean(${route.if})`);
  for (const [action, changes, expected] of [
    ['opened', {}, true], ['reopened', {}, true], ['synchronize', {}, true],
    ['ready_for_review', {}, true], ['edited', { body: {} }, false],
    ['edited', { title: {} }, false], ['edited', { title: {}, body: {} }, false],
    ['edited', { base: {}, body: {} }, true], ['edited', {}, true],
  ]) {
    assert.equal(shouldRun({ event: { action, changes } }), expected, JSON.stringify({ action, changes }));
  }
});

test('macOS SQLite group steps time out well before the job so a hang keeps its log', () => {
  const workflow = parse(readFileSync(resolve(root, '.github/workflows/session-storage-qualification.yml'), 'utf8'));
  const suite = workflow.jobs.suite;
  for (const name of ['SQLite runtime, session store and workflow observations', 'Remaining SQLite tests']) {
    const step = suite.steps.find(item => item.name === name);
    assert.ok(step, name);
    assert.ok(Number.isInteger(step['timeout-minutes']), name + ' needs timeout-minutes');
    // Two groups plus build must fit inside the job limit, and a cancelled job loses the log.
    assert.ok(step['timeout-minutes'] * 2 < suite['timeout-minutes'], name);
  }
});

test('SQLite PRs measure every workload once and manual qualification repeats macOS SQLite', () => {
  const workflow = parse(readFileSync(resolve(root, '.github/workflows/session-storage-qualification.yml'), 'utf8'));
  assert.ok(workflow.on.pull_request.paths.includes('.github/workflows/session-storage-qualification.yml'));
  assert.ok('workflow_dispatch' in workflow.on);
  const matrix = workflow.jobs.measure.strategy.matrix;
  assert.deepEqual(matrix.os, ['macos-15']);
  assert.deepEqual(matrix.format, ['sqlite']);
  assert.deepEqual(matrix.records, ['724,10000,100000']);
  assert.equal(matrix.run, "${{ fromJSON(github.event_name == 'pull_request' && '[1]' || '[1,2,3]') }}");
  assert.deepEqual(matrix.include, [
    { format: 'json', records: '724,10000', run: 1, os: 'macos-15' },
    { format: 'sqlite', records: '724,10000', run: 1, os: 'windows-2022', system: 'Windows' },
    { format: 'json', records: '724,10000', run: 1, os: 'windows-2022', system: 'Windows' },
  ]);
});
