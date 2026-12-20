import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, realpathSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import {
  assertShellSubprocess,
  classifyShellSubprocessTimeout,
  parseMacOsSampleSummary,
  parseOwnedProcessGroupOutput,
  runShellSubprocess,
} from './fixtures/shellSubprocess.mjs';

const run = (source, options = {}) => spawnSync(process.execPath, ['-e', source], {
  encoding: 'utf8', ...options,
});

const isAlivePosix = pid => {
  try { process.kill(pid, 0); }
  catch (err) { return err.code !== 'ESRCH'; }
  if (process.platform === 'linux') {
    try {
      const status = readFileSync(`/proc/${pid}/status`, 'utf8');
      if (/^State:\s*[ZX]\b/m.test(status)) return false;
    } catch (err) {
      if (err.code === 'ENOENT') return false;
    }
  }
  return true;
};

const waitForDescendantExit = async (pidFile, label) => {
  if (process.platform === 'win32') return;
  const descendantPid = Number(readFileSync(pidFile, 'utf8').trim());
  assert.ok(Number.isInteger(descendantPid) && descendantPid > 0, `invalid descendant pid: ${descendantPid}`);
  const deadline = Date.now() + 1000;
  while (Date.now() < deadline) {
    if (!isAlivePosix(descendantPid)) return;
    await new Promise(resolve => setTimeout(resolve, 20));
  }
  assert.fail(`${label} (pid ${descendantPid})`);
};

const cleanupDescendant = pidFile => {
  try {
    const pid = Number(readFileSync(pidFile, 'utf8').trim());
    if (Number.isInteger(pid) && pid > 0) process.kill(pid, 'SIGKILL');
  } catch { /* already exited */ }
};

test('shell timeout retains child progress, both streams and process outcome', () => {
  const result = run(`
    require('node:fs').writeSync(1, 'output before stall');
    require('node:fs').writeSync(2, '[shell-fixture] waiting for renderer');
    setInterval(() => {}, 1000);
  `, { timeout: 2000 });
  assert.equal(result.error?.code, 'ETIMEDOUT');
  assert.throws(() => assertShellSubprocess(result), error => {
    assert.match(error.message, /output before stall/);
    assert.match(error.message, /\[shell-fixture\] waiting for renderer/);
    assert.ok(error.message.includes(`"pid":${result.pid}`));
    assert.ok(error.message.includes(`"status":${result.status}`));
    assert.ok(error.message.includes(`"signal":${JSON.stringify(result.signal)}`));
    assert.equal(error.cause, result.error);
    return true;
  });
});

test('shell nonzero exit retains both streams and exit status', () => {
  const result = run(`console.log('child output'); console.error('child error'); process.exit(7);`);
  assert.throws(() => assertShellSubprocess(result), error => {
    assert.match(error.message, /child output/);
    assert.match(error.message, /child error/);
    assert.ok(error.message.includes('"status":7'));
    return true;
  });
});

test('shell successful exit remains successful', () => {
  assert.doesNotThrow(() => assertShellSubprocess(run('console.log("passed");')));
});

test('runShellSubprocess honors the requested child working directory', async () => {
  const cwd = mkdtempSync(join(tmpdir(), 'orkworks-shell-cwd-'));
  try {
    const result = await runShellSubprocess(process.execPath, ['-e', 'console.log(process.cwd())'], { cwd });
    assertShellSubprocess(result);
    assert.equal(realpathSync(result.stdout.trim()), realpathSync(cwd));
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
});

test('runShellSubprocess returns on clean child exit even when a descendant inherits stdio', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'orkworks-shell-subprocess-'));
  const pidFile = join(dir, 'descendant.pid');
  try {
    const started = performance.now();
    const result = await runShellSubprocess(process.execPath, ['-e', `
      const { spawn } = require('node:child_process');
      const { writeFileSync } = require('node:fs');
      const descendant = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 10000)'], { stdio: 'inherit' });
      writeFileSync(${JSON.stringify(pidFile)}, String(descendant.pid));
      descendant.unref();
      writeFileSync(1, 'child stdout before exit');
      writeFileSync(2, '[shell-fixture] process exit: 0');
      process.exit(0);
    `], { timeout: 2000, logDir: dir });
    const elapsedMs = performance.now() - started;
    assert.equal(result.error, null);
    assert.equal(result.status, 0);
    assert.equal(result.signal, null);
    assert.equal(result.lifecycle.completion, 'exit-event');
    assert.equal(result.lifecycle.timeout, null);
    assert.ok(Number.isFinite(result.lifecycle.spawnedMs));
    assert.ok(result.lifecycle.finishedMs >= result.lifecycle.spawnedMs);
    assert.match(result.stdout, /child stdout before exit/);
    assert.match(result.stderr, /\[shell-fixture\] process exit: 0/);
    assert.ok(elapsedMs < 1500, `expected prompt exit before 2000ms timeout, took ${Math.round(elapsedMs)}ms`);
    assert.doesNotThrow(() => assertShellSubprocess(result));
    await waitForDescendantExit(pidFile, 'lingering descendant survived clean child exit');
  } finally {
    cleanupDescendant(pidFile);
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('runShellSubprocess times out stalled child, terminates descendants, and retains both streams', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'orkworks-shell-subprocess-'));
  const pidFile = join(dir, 'stalled-descendant.pid');
  try {
    const result = await runShellSubprocess(process.execPath, ['-e', `
      const { spawn } = require('node:child_process');
      const { writeFileSync } = require('node:fs');
      const descendant = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 10000)'], { stdio: 'inherit' });
      writeFileSync(${JSON.stringify(pidFile)}, String(descendant.pid));
      writeFileSync(1, 'stalled stdout');
      writeFileSync(2, '[shell-fixture] waiting for renderer');
      setInterval(() => {}, 1000);
    `], { timeout: 1500, logDir: dir });
    assert.equal(result.error?.code, 'ETIMEDOUT');
    assert.ok(Number.isFinite(result.lifecycle.spawnedMs));
    assert.ok(result.lifecycle.timeout.elapsedMs >= 1400);
    assert.equal(result.lifecycle.timeout.exitCode, null);
    assert.equal(result.lifecycle.timeout.signalCode, null);
    assert.ok(['exit-event', 'force-fallback'].includes(result.lifecycle.completion));
    assert.ok(result.lifecycle.finishedMs >= result.lifecycle.timeout.elapsedMs);
    assert.equal(result.lifecycle.timeout.classification.boundary, 'renderer-work-watchdog');
    assert.equal(result.lifecycle.timeout.classification.markers.work, true);
    assert.equal(result.lifecycle.timeout.preKillStackSummary.status, 'skipped');
    if (process.platform !== 'win32') {
      assert.equal(result.lifecycle.timeout.preKillProcessGroup.status, 'captured');
      assert.ok(result.lifecycle.timeout.preKillProcessGroup.memberCount >= 2);
      assert.equal(result.lifecycle.timeout.classification.processBoundary, 'main-alive-with-descendants');
    }
    assert.throws(() => assertShellSubprocess(result), error => {
      assert.ok(error.message.includes(JSON.stringify(result.lifecycle)));
      assert.match(error.message, /stalled stdout/);
      assert.match(error.message, /\[shell-fixture\] waiting for renderer/);
      assert.ok(error.message.includes(`"pid":${result.pid}`));
      assert.equal(error.cause, result.error);
      return true;
    });
    await waitForDescendantExit(pidFile, 'stalled descendant survived timeout cleanup');
  } finally {
    cleanupDescendant(pidFile);
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('runShellSubprocess retains streams and exit code on nonzero exit', async () => {
  const result = await runShellSubprocess(process.execPath, ['-e', `
    console.log('child out');
    console.error('child err');
    process.exit(7);
  `], { timeout: 2000 });
  assert.equal(result.error, null);
  assert.equal(result.status, 7);
  assert.throws(() => assertShellSubprocess(result), error => {
    assert.match(error.message, /child out/);
    assert.match(error.message, /child err/);
    assert.ok(error.message.includes('"status":7'));
    return true;
  });
});

test('runShellSubprocess surfaces spawn errors without hanging', async () => {
  const result = await runShellSubprocess('/nonexistent-orkworks-shell-binary', [], { timeout: 2000 });
  assert.equal(result.error?.code, 'ENOENT');
  assert.equal(result.lifecycle.completion, 'error-event');
  assert.equal(result.lifecycle.spawnedMs, null);
  assert.equal(result.lifecycle.timeout, null);
  assert.throws(() => assertShellSubprocess(result), error => {
    assert.equal(error.cause, result.error);
    return true;
  });
});

test('parseOwnedProcessGroupOutput keeps only owned processes, strips paths, and bounds members', () => {
  const sample = [
    '    1     0     1 Ss   /sbin/launchd',
    '  999     1   999 S    /Users/secret-user/unrelated/app --token=abc',
    ' 4200   100  4200 Ss   /Users/froomiebot/Library/Caches/Electron.app/Contents/MacOS/Electron',
    ' 4205  4200  4200 S    /Users/froomiebot/Library/Caches/Electron Helper (Renderer)',
    ' 4202  4200  4200 U    ' + '/opt/' + 'a'.repeat(80),
  ].join('\n');

  const bounded = parseOwnedProcessGroupOutput(sample, 4200, 2);
  assert.equal(bounded.status, 'captured');
  assert.equal(bounded.mainState, 'Ss');
  assert.equal(bounded.memberCount, 3);
  assert.equal(bounded.truncated, true);
  assert.equal(bounded.members.length, 2);
  assert.deepEqual(bounded.members[0], {
    pid: 4200,
    ppid: 100,
    pgid: 4200,
    stat: 'Ss',
    comm: 'Electron',
  });
  assert.equal(bounded.members[1].pid, 4202);
  assert.equal(bounded.members[1].stat, 'U');
  assert.equal(bounded.members[1].comm.length, 64);
  assert.ok(!JSON.stringify(bounded).includes('secret-user'));
  assert.ok(!JSON.stringify(bounded).includes('/Users/'));

  const empty = parseOwnedProcessGroupOutput('1 0 1 Ss /sbin/launchd\n', 4200);
  assert.deepEqual(empty, {
    status: 'empty',
    mainState: null,
    memberCount: 0,
    truncated: false,
    members: [],
  });
});

test('classifyShellSubprocessTimeout distinguishes startup, renderer work, post-quit markers, and process boundaries', () => {
  assert.equal(
    classifyShellSubprocessTimeout({
      lifecycle: { spawnedMs: null },
      stderr: '',
      preKillProcessGroup: { status: 'unavailable', mainState: null, memberCount: 0, truncated: false, members: [] },
    }).boundary,
    'pre-spawn-watchdog',
  );

  // Scenario text or unprefixed text must not spoof a quit marker.
  const startupOnly = classifyShellSubprocessTimeout({
    lifecycle: { spawnedMs: 1 },
    stderr: [
      'exiting app: 0',
      '[shell-fixture] {"scenario":"app quit: 0","elapsedMs":10,"stage":"creating window"}',
    ].join('\n'),
    preKillProcessGroup: { status: 'captured', mainState: 'S', memberCount: 1, truncated: false, members: [] },
  });
  assert.equal(startupOnly.boundary, 'startup-watchdog');
  assert.equal(startupOnly.processBoundary, 'main-alive-alone');
  assert.equal(startupOnly.markers.startup, true);
  assert.equal(startupOnly.markers.appQuit, false);

  const rendererWork = classifyShellSubprocessTimeout({
    lifecycle: { spawnedMs: 1 },
    stderr: '[webgl-font] creating window\n[webgl-font] waiting for glyph samples\n',
    preKillProcessGroup: { status: 'captured', mainState: 'R', memberCount: 2, truncated: false, members: [] },
  });
  assert.equal(rendererWork.boundary, 'renderer-work-watchdog');
  assert.equal(rendererWork.processBoundary, 'main-alive-with-descendants');

  const postQuitShell = classifyShellSubprocessTimeout({
    lifecycle: { spawnedMs: 1 },
    stderr: [
      '[shell-fixture] {"scenario":"sidebar-icon-rail","elapsedMs":440,"stage":"exiting app: 0"}',
      '[shell-fixture] {"scenario":"sidebar-icon-rail","elapsedMs":445,"stage":"app quit: 0"}',
      '[shell-fixture] {"scenario":"sidebar-icon-rail","elapsedMs":445,"stage":"process exit: 0"}',
    ].join('\n'),
    preKillProcessGroup: { status: 'captured', mainState: 'Z+', memberCount: 2, truncated: false, members: [] },
  });
  assert.equal(postQuitShell.boundary, 'post-quit-marker-watchdog');
  assert.equal(postQuitShell.processBoundary, 'main-zombie-or-gone-with-descendants');
  assert.equal(postQuitShell.markers.exitingApp, true);
  assert.equal(postQuitShell.markers.appQuit, true);
  assert.equal(postQuitShell.markers.processExit, true);

  assert.equal(
    classifyShellSubprocessTimeout({
      lifecycle: { spawnedMs: 1 },
      stderr: '[color-reports] exiting app: 0\n',
      preKillProcessGroup: { status: 'captured', mainState: 'Z', memberCount: 1, truncated: false, members: [] },
    }).processBoundary,
    'main-zombie-alone',
  );
  assert.equal(
    classifyShellSubprocessTimeout({
      lifecycle: { spawnedMs: 1 },
      stderr: '[webgl-font] assertions passed; exiting app: 0\n',
      preKillProcessGroup: { status: 'empty', mainState: null, memberCount: 0, truncated: false, members: [] },
    }).processBoundary,
    'no-owned-processes',
  );
  assert.equal(
    classifyShellSubprocessTimeout({
      lifecycle: { spawnedMs: 1 },
      stderr: '[webgl-font] assertions passed; exiting app: 0\n',
      preKillProcessGroup: { status: 'unsupported', mainState: null, memberCount: 0, truncated: false, members: [] },
    }).processBoundary,
    'unobserved',
  );
});

// These tests exercise sampling after shutdown markers. Keep startup bounded
// separately so a slow Node launch cannot consume the simulated watchdog.
async function runPostQuitFixture(t, dir, pidFile, markers, options = {}) {
  const timeout = 1200;
  const realTimeout = setTimeout;
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const pending = runShellSubprocess(process.execPath, ['-e', `
    const { spawn } = require('node:child_process');
    const { writeFileSync } = require('node:fs');
    const descendant = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], { stdio: 'inherit' });
    for (const marker of ${JSON.stringify(markers)}) {
      writeFileSync(2, '[shell-fixture] ' + JSON.stringify(marker) + '\\n');
    }
    writeFileSync(${JSON.stringify(pidFile)}, String(descendant.pid));
    setInterval(() => {}, 1000);
  `], { timeout, logDir: dir, ...options });

  const deadline = performance.now() + 5000;
  while (!existsSync(pidFile) && performance.now() < deadline) {
    await new Promise(resolve => realTimeout(resolve, 20));
  }
  const ready = existsSync(pidFile);
  // Fire even on setup failure so the watchdog cleans up the owned group.
  t.mock.timers.tick(timeout);
  // Without a marker, sampling is skipped and the force fallback can already
  // be queued on the test clock. Drain it before restoring real timers.
  if (!ready) t.mock.timers.runAll();
  t.mock.timers.reset();
  const result = await pending;
  assert.ok(ready, 'post-quit fixture did not publish its descendant PID within 5s');
  return result;
}

test('runShellSubprocess classifies post-quit stall with pre-kill owned process snapshot and cleans up descendants', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'orkworks-shell-post-quit-'));
  const pidFile = join(dir, 'post-quit-descendant.pid');
  const sampleDirPrefix = `orkworks-shell-sample-${process.pid}-`;
  const beforeTmpSamples =
    process.platform === 'darwin'
      ? new Set(readdirSync('/tmp').filter(name => name.endsWith('.sample.txt')))
      : new Set();
  try {
    const result = await runPostQuitFixture(t, dir, pidFile, [
      { scenario: 'post-quit-repro', elapsedMs: 12, stage: 'exiting app: 0' },
      { scenario: 'post-quit-repro', elapsedMs: 14, stage: 'app quit: 0' },
    ]);

    assert.equal(result.error?.code, 'ETIMEDOUT');
    assert.equal(result.lifecycle.timeout.classification.boundary, 'post-quit-marker-watchdog');
    assert.equal(result.lifecycle.timeout.classification.markers.exitingApp, true);
    assert.equal(result.lifecycle.timeout.classification.markers.appQuit, true);
    if (process.platform !== 'win32') {
      const snap = result.lifecycle.timeout.preKillProcessGroup;
      assert.equal(snap.status, 'captured');
      assert.ok(snap.memberCount >= 2);
      assert.equal(snap.members[0].pid, result.pid);
      assert.ok(snap.members.every(member => !member.comm.includes('/')));
      assert.equal(result.lifecycle.timeout.classification.processBoundary, 'main-alive-with-descendants');
    }
    const stack = result.lifecycle.timeout.preKillStackSummary;
    if (process.platform === 'darwin') {
      // `sample` can exceed its bounded timeout when the full suite loads the
      // machine; that degradation is covered by the sample-timeout test below.
      // Any other unavailable reason (spawn/exit/report failure) is a real defect.
      const loadTimedOut = stack.status === 'unavailable' &&
        stack.processes.length >= 1 &&
        stack.processes.every(proc => proc.status === 'unavailable' && proc.reason === 'sample-timeout');
      if (loadTimedOut) {
        t.diagnostic('macOS sample timed out under load; skipping stack-detail assertions');
      } else {
        assert.equal(stack.status, 'captured', JSON.stringify(stack));
      }
      if (stack.status === 'captured') {
        assert.ok(stack.processes.length >= 1);
        assert.equal(stack.processes[0].pid, result.pid);
        assert.ok(stack.processes[0].threads.length >= 1);
        assert.ok(stack.processes[0].threads[0].frames.length >= 1);
        const serialized = JSON.stringify(stack);
        assert.ok(!serialized.includes('/Users/'));
        assert.ok(!/0x[0-9a-f]+/i.test(serialized));
      }
      assert.deepEqual(
        readdirSync(tmpdir()).filter(name => name.startsWith(sampleDirPrefix)),
        [],
      );
      const leakedTmpSamples = readdirSync('/tmp')
        .filter(name => name.endsWith('.sample.txt') && !beforeTmpSamples.has(name))
        .filter(name => {
          try {
            return readFileSync(join('/tmp', name), 'utf8').includes(`(pid ${result.pid})`);
          } catch {
            return false;
          }
        });
      assert.deepEqual(leakedTmpSamples, []);
    } else {
      assert.equal(stack.status, 'unsupported');
    }
    assert.throws(() => assertShellSubprocess(result), error => {
      assert.match(error.message, /post-quit-marker-watchdog/);
      assert.match(error.message, /preKillProcessGroup/);
      assert.match(error.message, /preKillStackSummary/);
      return true;
    });
    await waitForDescendantExit(pidFile, 'post-quit descendant survived timeout cleanup');
  } finally {
    cleanupDescendant(pidFile);
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('runShellSubprocess degrades cleanly on sample timeout without leaking temp files or descendants', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'orkworks-shell-sample-timeout-'));
  const pidFile = join(dir, 'sample-timeout-descendant.pid');
  const sampleDirPrefix = `orkworks-shell-sample-${process.pid}-`;
  const beforeTmpSamples =
    process.platform === 'darwin'
      ? new Set(readdirSync('/tmp').filter(name => name.endsWith('.sample.txt')))
      : new Set();
  try {
    const result = await runPostQuitFixture(t, dir, pidFile, [
      { scenario: 'sample-timeout', elapsedMs: 10, stage: 'exiting app: 0' },
    ], { sampleTimeoutMs: 1 });

    assert.equal(result.error?.code, 'ETIMEDOUT');
    assert.equal(result.lifecycle.timeout.classification.boundary, 'post-quit-marker-watchdog');
    const stack = result.lifecycle.timeout.preKillStackSummary;
    if (process.platform === 'darwin') {
      assert.equal(stack.status, 'unavailable');
      assert.ok(stack.processes.length >= 1);
      assert.ok(stack.processes.every(proc => proc.status === 'unavailable' && proc.reason === 'sample-timeout'));
      assert.deepEqual(
        readdirSync(tmpdir()).filter(name => name.startsWith(sampleDirPrefix)),
        [],
      );
      const leakedTmpSamples = readdirSync('/tmp')
        .filter(name => name.endsWith('.sample.txt') && !beforeTmpSamples.has(name))
        .filter(name => {
          try {
            return readFileSync(join('/tmp', name), 'utf8').includes(`(pid ${result.pid})`);
          } catch {
            return false;
          }
        });
      assert.deepEqual(leakedTmpSamples, []);
    } else {
      assert.equal(stack.status, 'unsupported');
    }
    await waitForDescendantExit(pidFile, 'descendant survived sample-timeout cleanup');
  } finally {
    cleanupDescendant(pidFile);
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('parseMacOsSampleSummary extracts bounded symbol-only call stacks without paths or addresses', () => {
  const sampleText = [
    'Analysis of sampling Electron (pid 57690) every 10 milliseconds',
    'Path: /Users/secret-user/Electron.app/Contents/MacOS/Electron',
    '',
    'Call graph:',
    '    100 Thread_1001   DispatchQueue_1: com.apple.main-thread  (serial)',
    '    + 100 start  (in dyld) + 6652  [0x1834f4d7c]',
    '    +   100 ElectronMain  (in Electron Framework) + 128  [0x107307140]',
    '    +     100 content::BrowserMainLoop::ShutdownThreadsAndCleanUp()  (in Electron Framework) + 412  [0x10738f658]',
    '    +       100 mach_msg2_trap  (in libsystem_kernel.dylib) + 8  [0x183589fcc]',
    '    100 Thread_1002: VizCompositorThread',
    '    + 100 thread_start  (in libsystem_pthread.dylib) + 8  [0x1835c3cd0]',
    '    +   100 gpu::SharedImageManager::ProduceMemory()  (in Electron Framework) + 88  [0x108001000]',
    '    100 Thread_1003',
    '    + 100 thread_start  (in libsystem_pthread.dylib) + 8  [0x1835c3cd0]',
    '    +   100 __psynch_cvwait  (in libsystem_kernel.dylib) + 8  [0x18358750c]',
    '    100 Thread_1004: NetworkConfigWatcher',
    '    + 100 thread_start  (in libsystem_pthread.dylib) + 8  [0x1835c3cd0]',
    '    +   100 kevent  (in libsystem_kernel.dylib) + 8  [0x183589fcc]',
    '',
    'Total number in stack (recursive counted multiple, when >=5):',
    'Binary Images:',
    '0x100000000 - 0x100010000 /Users/secret-user/Electron.app/Contents/MacOS/Electron',
  ].join('\n');

  const summary = parseMacOsSampleSummary(sampleText, { maxThreads: 3, maxFrames: 3 });
  assert.equal(summary.status, 'captured');
  assert.equal(summary.threadCount, 4);
  assert.equal(summary.truncated, true);
  assert.equal(summary.threads.length, 3);
  assert.match(summary.threads[0].name, /com\.apple\.main-thread/);
  assert.deepEqual(summary.threads[0].frames, [
    'ElectronMain (in Electron Framework)',
    'content::BrowserMainLoop::ShutdownThreadsAndCleanUp() (in Electron Framework)',
    'mach_msg2_trap (in libsystem_kernel.dylib)',
  ]);
  // Named threads (VizCompositorThread, NetworkConfigWatcher) are prioritized over unnamed workers.
  assert.deepEqual(
    summary.threads.slice(1).map(thread => thread.name),
    ['Thread_1002: VizCompositorThread', 'Thread_1004: NetworkConfigWatcher'],
  );
  const serialized = JSON.stringify(summary);
  assert.ok(!serialized.includes('secret-user'));
  assert.ok(!serialized.includes('/Users/'));
  assert.ok(!/0x[0-9a-f]+/i.test(serialized));

  assert.deepEqual(parseMacOsSampleSummary('no call graph here'), {
    status: 'empty',
    threadCount: 0,
    truncated: false,
    threads: [],
  });
});
