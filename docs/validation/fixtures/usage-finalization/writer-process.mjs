// Shared by the test runner and the survivor that launches a peer writer.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { dirname } from 'node:path';

export function interrupt(file, step, point) {
  runChild(file, `model.withWorkspace('fixture.db', db => model.transition(db, ${JSON.stringify(step)}, checkpoint))`, point);
}

export function runChild(file, action, point) {
  const child = spawnSync(process.execPath, ['--input-type=module', '-'], {
    cwd: dirname(file),
    input: `import { unlinkSync, writeSync } from 'node:fs';
      import * as model from ${JSON.stringify(new URL('./model.mjs', import.meta.url).href)};
      function checkpoint(position) {
        if (position === ${JSON.stringify(point)}) {
          writeSync(1, position);
          process.kill(process.pid, 'SIGKILL');
        }
      }
      ${action}`,
    encoding: 'utf8', timeout: 15000,
  });
  assert.ifError(child.error);
  if (!point) {
    assert.equal(child.status, 0, child.stderr);
    return;
  }
  assert.equal(child.stdout, point, child.stderr);
  if (process.platform === 'win32') assert.notEqual(child.status, 0);
  else assert.equal(child.signal, 'SIGKILL', child.stderr);
}
