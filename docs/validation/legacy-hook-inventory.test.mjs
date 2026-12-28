import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { pythonCommand } from './python-command.mjs';

test('legacy hook inventory uses only synthetic account metadata and cannot remove files', () => {
  const fixture = fileURLToPath(new URL('./legacy-hook-inventory.test.py', import.meta.url));
  const result = spawnSync(pythonCommand, ['-I', '-B', fixture], { encoding: 'utf8', timeout: 30000 });
  assert.equal(result.status, 0, result.error?.message ?? result.stderr);
  assert.match(result.stderr, /Ran [1-9]\d* tests/);
});
