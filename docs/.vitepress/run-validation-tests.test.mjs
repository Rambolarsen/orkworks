import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

import {
  EXCLUDED_TESTS,
  ISOLATED_TESTS,
  discoverValidationTests,
} from '../validation/run-tests.mjs';

const docsDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function makeFixture(t, files) {
  const root = mkdtempSync(join(tmpdir(), 'orkworks-docs-validation-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const rel of files) {
    const target = join(root, rel);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, '// fixture\n');
  }
  return root;
}

test('discovers all real docs/validation tests while honoring explicit exclusions', () => {
  const { isolated, batched, excluded } = discoverValidationTests(docsDir);
  assert.deepEqual(isolated, [...ISOLATED_TESTS]);
  assert.deepEqual(excluded, [...EXCLUDED_TESTS.keys()].sort());
  assert.ok(batched.length >= 41, `expected at least 41 batched tests, got ${batched.length}`);
  assert.ok(
    isolated.length + batched.length >= 42,
    `expected at least 42 active docs:check validation tests, got ${isolated.length + batched.length}`,
  );
  for (const excludedPath of EXCLUDED_TESTS.keys()) {
    assert.ok(!batched.includes(excludedPath), `${excludedPath} must be excluded`);
    assert.ok(!isolated.includes(excludedPath), `${excludedPath} must not be in isolated`);
  }
});

test('discovers nested *.test.mjs files in sorted order and ignores non-test files', t => {
  const root = makeFixture(t, [
    'validation/b.test.mjs',
    'validation/a.test.mjs',
    'validation/helper.mjs',
    'validation/nested/c.test.mjs',
    'validation/skip.test.mjs',
  ]);
  const result = discoverValidationTests(root, {
    excluded: new Map([['validation/skip.test.mjs', 'test exclusion']]),
    isolated: new Set(['validation/a.test.mjs']),
  });
  assert.deepEqual(result.isolated, ['validation/a.test.mjs']);
  assert.deepEqual(result.batched, ['validation/b.test.mjs', 'validation/nested/c.test.mjs']);
  assert.deepEqual(result.excluded, ['validation/skip.test.mjs']);
});

test('fails loudly when an excluded test path no longer exists', t => {
  const root = makeFixture(t, ['validation/a.test.mjs']);
  assert.throws(
    () =>
      discoverValidationTests(root, {
        excluded: new Map([['validation/stale.test.mjs', 'stale']]),
        isolated: new Set(),
      }),
    /stale\.test\.mjs/,
  );
});

test('fails loudly when zero validation tests are discovered', t => {
  const root = makeFixture(t, ['validation/helper.mjs']);
  assert.throws(
    () => discoverValidationTests(root, { excluded: new Map(), isolated: new Set() }),
    /no validation tests/i,
  );
});
