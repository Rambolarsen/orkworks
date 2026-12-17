#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { dirname, posix, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// Explicit exclusions for validation tests that either require external fixtures
// or are invoked in dedicated CI steps (keep every entry present on disk).
export const EXCLUDED_TESTS = new Map([
  [
    'validation/copilot-plan-review-offline.test.mjs',
    'Requires external disposable @microsoft/copilot-sdk@2.0.4 project via ORKWORKS_COPILOT_FIXTURE_PACKAGE',
  ],
  [
    'validation/ahp-observation-fixture.test.mjs',
    'Run explicitly in dedicated pr-ci.yml ahp-observation-check step',
  ],
  [
    'validation/copilot-plan-review-loopback.test.mjs',
    'Run explicitly in dedicated pr-ci.yml offline-copilot-checks step',
  ],
  [
    'validation/fixtures/copilot-native-plan-review/preflight.test.mjs',
    'Run explicitly in dedicated pr-ci.yml offline-copilot-checks step',
  ],
]);

// Tests executed in their own node --test process before the batched suite.
export const ISOLATED_TESTS = new Set([
  'validation/parent-native-packet.test.mjs',
]);

function walkTests(dir, docsDir, acc) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      walkTests(full, docsDir, acc);
    } else if (entry.isFile() && entry.name.endsWith('.test.mjs')) {
      acc.push(relative(docsDir, full).split(sep).join(posix.sep));
    }
  }
}

export function discoverValidationTests(
  docsDir,
  { excluded = EXCLUDED_TESTS, isolated = ISOLATED_TESTS } = {},
) {
  const validationDir = resolve(docsDir, 'validation');
  if (!existsSync(validationDir)) {
    throw new Error(`Validation directory not found: ${validationDir}`);
  }

  for (const excludedPath of excluded.keys()) {
    if (!existsSync(resolve(docsDir, excludedPath))) {
      throw new Error(`Excluded validation test does not exist on disk: ${excludedPath}`);
    }
  }

  const found = [];
  walkTests(validationDir, docsDir, found);
  found.sort((a, b) => a.localeCompare(b));

  const isolatedList = [];
  const batched = [];
  for (const rel of found) {
    if (excluded.has(rel)) continue;
    if (isolated.has(rel)) {
      isolatedList.push(rel);
    } else {
      batched.push(rel);
    }
  }

  if (isolatedList.length === 0 && batched.length === 0) {
    throw new Error(`No validation tests discovered under ${validationDir}`);
  }

  return {
    isolated: isolatedList,
    batched,
    excluded: [...excluded.keys()].sort((a, b) => a.localeCompare(b)),
  };
}

function runBatch(docsDir, files) {
  if (files.length === 0) return;
  const result = spawnSync(process.execPath, ['--test', ...files], {
    cwd: docsDir,
    stdio: 'inherit',
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const docsDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
  const { isolated, batched } = discoverValidationTests(docsDir);
  for (const file of isolated) {
    runBatch(docsDir, [file]);
  }
  runBatch(docsDir, batched);
}
