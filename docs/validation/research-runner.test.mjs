import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { pythonCommand } from './python-command.mjs';

test('research runner drives simulated App Server peers only', { skip: process.platform === 'win32' }, () => {
  const cwd = fileURLToPath(new URL('./research-runner/', import.meta.url));
  const run = spawnSync(pythonCommand, ['-I', '-B', '-m', 'unittest', 'discover', '-s', cwd, '-v'], {
    cwd, encoding: 'utf8', timeout: 30000,
  });
  assert.equal(run.status, 0, run.error?.message ?? run.stderr);
  assert.match(run.stderr, /Ran [1-9]\d* tests/);
});
