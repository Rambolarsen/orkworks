import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, posix } from 'node:path';

const MAX_PROCESS_GROUP_MEMBERS = 16;
const MAX_COMM_LENGTH = 64;
const FIXTURE_PREFIXES = ['[shell-fixture] ', '[color-reports] ', '[webgl-font] '];

const emptyProcessSnapshot = status => ({
  status,
  mainState: null,
  memberCount: 0,
  truncated: false,
  members: [],
});

export function parseOwnedProcessGroupOutput(output, childPid, maxMembers = MAX_PROCESS_GROUP_MEMBERS) {
  if (!Number.isInteger(childPid) || childPid <= 0) {
    return emptyProcessSnapshot('empty');
  }
  const owned = [];
  for (const line of String(output ?? '').split(/\r?\n/)) {
    const match = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(line);
    if (!match) continue;
    const pid = Number(match[1]);
    const ppid = Number(match[2]);
    const pgid = Number(match[3]);
    if (pgid !== childPid && pid !== childPid && ppid !== childPid) continue;
    const stat = match[4];
    const comm = posix.basename(match[5].trim()).slice(0, MAX_COMM_LENGTH);
    owned.push({ pid, ppid, pgid, stat, comm });
  }
  if (owned.length === 0) {
    return emptyProcessSnapshot('empty');
  }
  owned.sort((a, b) => (a.pid === childPid ? -1 : b.pid === childPid ? 1 : a.pid - b.pid));
  const mainState = owned.find(member => member.pid === childPid)?.stat ?? null;
  return {
    status: 'captured',
    mainState,
    memberCount: owned.length,
    truncated: owned.length > maxMembers,
    members: owned.slice(0, maxMembers),
  };
}

function captureOwnedProcessGroupSnapshot(childPid, { detached, platform = process.platform } = {}) {
  if (!detached || platform === 'win32' || !Number.isInteger(childPid) || childPid <= 0) {
    return emptyProcessSnapshot('unsupported');
  }
  try {
    const probe = spawnSync('ps', ['-axo', 'pid=,ppid=,pgid=,stat=,comm='], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 500,
      maxBuffer: 512 * 1024,
    });
    if (probe.error || probe.status !== 0 || typeof probe.stdout !== 'string') {
      return emptyProcessSnapshot('unavailable');
    }
    return parseOwnedProcessGroupOutput(probe.stdout, childPid);
  } catch {
    return emptyProcessSnapshot('unavailable');
  }
}

function extractFixtureStage(line) {
  for (const prefix of FIXTURE_PREFIXES) {
    if (!line.startsWith(prefix)) continue;
    const rest = line.slice(prefix.length).trim();
    if (!rest) return null;
    if (prefix === '[shell-fixture] ' && rest.startsWith('{')) {
      try {
        const parsed = JSON.parse(rest);
        return typeof parsed?.stage === 'string' ? parsed.stage : null;
      } catch {
        return null;
      }
    }
    return rest;
  }
  return null;
}

export function classifyShellSubprocessTimeout({ lifecycle, stderr, preKillProcessGroup }) {
  const markers = {
    startup: false,
    work: false,
    exitingApp: false,
    appWillQuit: false,
    appQuit: false,
    processExit: false,
  };
  for (const line of String(stderr ?? '').split(/\r?\n/)) {
    const stage = extractFixtureStage(line);
    if (!stage) continue;
    if (stage.startsWith('exiting app:') || stage.startsWith('assertions passed; exiting app:')) {
      markers.exitingApp = true;
    } else if (stage === 'app will-quit') {
      markers.appWillQuit = true;
    } else if (stage.startsWith('app quit:')) {
      markers.appQuit = true;
    } else if (stage.startsWith('process exit:')) {
      markers.processExit = true;
    } else if (
      stage.startsWith('evaluate:') ||
      stage.startsWith('waitFor:') ||
      stage === 'waiting for renderer' ||
      stage === 'waiting for glyph samples' ||
      stage === 'destroying window' ||
      stage === 'capturing failure'
    ) {
      markers.work = true;
    } else if (
      stage === 'importing Electron' ||
      stage === 'waiting for app ready' ||
      stage === 'creating window' ||
      stage === 'loading fixture'
    ) {
      markers.startup = true;
    }
  }

  let boundary;
  if (lifecycle?.spawnedMs == null) {
    boundary = 'pre-spawn-watchdog';
  } else if (markers.exitingApp || markers.appWillQuit || markers.appQuit || markers.processExit) {
    boundary = 'post-quit-marker-watchdog';
  } else if (markers.work) {
    boundary = 'renderer-work-watchdog';
  } else {
    boundary = 'startup-watchdog';
  }

  let processBoundary;
  if (
    !preKillProcessGroup ||
    preKillProcessGroup.status === 'unavailable' ||
    preKillProcessGroup.status === 'unsupported'
  ) {
    processBoundary = 'unobserved';
  } else if (preKillProcessGroup.status === 'empty') {
    processBoundary = 'no-owned-processes';
  } else {
    const mainPresent =
      typeof preKillProcessGroup.mainState === 'string' && preKillProcessGroup.mainState.length > 0;
    const mainIsZombie = mainPresent && /^Z/i.test(preKillProcessGroup.mainState);
    if (mainPresent && !mainIsZombie) {
      processBoundary =
        preKillProcessGroup.memberCount > 1 ? 'main-alive-with-descendants' : 'main-alive-alone';
    } else if (mainIsZombie && preKillProcessGroup.memberCount === 1) {
      processBoundary = 'main-zombie-alone';
    } else {
      processBoundary = 'main-zombie-or-gone-with-descendants';
    }
  }

  return { boundary, processBoundary, markers };
}

const readLog = path => {
  try { return readFileSync(path, 'utf8'); }
  catch { return ''; }
};

/**
 * Run a shell fixture subprocess with file-backed stdio so lingering helper
 * descendants holding inherited descriptors cannot stall completion after the
 * direct child exits. On POSIX, run in an owned process group so clean exit,
 * timeouts, and parent interrupts clean up descendant helpers too.
 */
export async function runShellSubprocess(command, args, options = {}) {
  const { env = process.env, timeout = 30000, logDir, windowsHide = true } = options;
  const ownDir = logDir ? null : mkdtempSync(join(tmpdir(), 'orkworks-shell-io-'));
  const dir = logDir ?? ownDir;
  const stdoutPath = join(dir, 'shell-subprocess-stdout.log');
  const stderrPath = join(dir, 'shell-subprocess-stderr.log');
  const detached = process.platform !== 'win32';
  const started = performance.now();
  const elapsedMs = () => Math.round(performance.now() - started);

  try {
    let stdoutFd;
    let stderrFd;
    let child;
    try {
      stdoutFd = openSync(stdoutPath, 'w');
      stderrFd = openSync(stderrPath, 'w');
      child = spawn(command, args, {
        env,
        stdio: ['ignore', stdoutFd, stderrFd],
        detached,
        windowsHide,
      });
    } finally {
      if (stdoutFd !== undefined) closeSync(stdoutFd);
      if (stderrFd !== undefined) closeSync(stderrFd);
    }

    const killTree = signal => {
      if (!child.pid) return;
      if (detached) {
        try { process.kill(-child.pid, signal); return; }
        catch (err) { if (err.code === 'ESRCH') return; }
      } else if (process.platform === 'win32') {
        try {
          const killed = spawnSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], {
            stdio: 'ignore', windowsHide: true, timeout: 3000,
          });
          if (!killed.error && killed.status === 0) return;
        } catch { /* fall back to direct kill */ }
      }
      try { child.kill(signal); }
      catch { /* already exited */ }
    };

    return await new Promise(resolve => {
      let settled = false;
      let timeoutError = null;
      let forceTimer = null;
      // Observe parent events, not inferred child or OS state.
      const lifecycle = { spawnedMs: null, timeout: null, completion: null, finishedMs: null };

      const forwardSignal = sig => {
        killTree('SIGKILL');
        process.off('SIGTERM', forwardSignal);
        process.off('SIGINT', forwardSignal);
        if (process.listenerCount(sig) === 0) {
          process.kill(process.pid, sig);
        }
      };

      const finish = (status, signal, error, completion) => {
        if (settled) return;
        settled = true;
        lifecycle.completion = completion;
        lifecycle.finishedMs = elapsedMs();
        clearTimeout(timer);
        if (forceTimer) clearTimeout(forceTimer);
        process.off('SIGTERM', forwardSignal);
        process.off('SIGINT', forwardSignal);
        if (detached && child.pid) {
          killTree(timeoutError ? 'SIGKILL' : 'SIGTERM');
        }
        const stderr = readLog(stderrPath);
        if (lifecycle.timeout) {
          lifecycle.timeout.classification = classifyShellSubprocessTimeout({
            lifecycle,
            stderr,
            preKillProcessGroup: lifecycle.timeout.preKillProcessGroup,
          });
        }
        resolve({
          pid: child.pid ?? null,
          status,
          signal,
          stdout: readLog(stdoutPath),
          stderr,
          error: error ?? timeoutError,
          lifecycle,
        });
      };

      process.on('SIGTERM', forwardSignal);
      process.on('SIGINT', forwardSignal);

      const timer = timeout > 0 ? setTimeout(() => {
        const timeoutElapsedMs = elapsedMs();
        const exitCode = child.exitCode;
        const signalCode = child.signalCode;
        const preKillProcessGroup = captureOwnedProcessGroupSnapshot(child.pid, { detached });
        lifecycle.timeout = {
          elapsedMs: timeoutElapsedMs,
          exitCode,
          signalCode,
          preKillProcessGroup,
          classification: null,
        };
        timeoutError = Object.assign(new Error(`Shell subprocess timed out after ${timeout}ms`), {
          code: 'ETIMEDOUT',
        });
        killTree('SIGKILL');
        forceTimer = setTimeout(() => {
          child.unref();
          finish(null, 'SIGKILL', timeoutError, 'force-fallback');
        }, 2000);
        forceTimer.unref();
      }, timeout) : null;

      child.once('spawn', () => { lifecycle.spawnedMs = elapsedMs(); });
      child.once('error', error => finish(null, null, error, 'error-event'));
      child.once('exit', (code, signal) => finish(code, signal, null, 'exit-event'));
    });
  } finally {
    if (ownDir) {
      try {
        rmSync(ownDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
      } catch (err) {
        if (process.platform !== 'win32' || !['EBUSY', 'ENOTEMPTY', 'EPERM'].includes(err.code)) {
          throw err;
        }
      }
    }
  }
}

export function assertShellSubprocess(result) {
  const details = JSON.stringify({
    pid: result.pid, status: result.status, signal: result.signal,
    error: result.error?.code ?? null,
    lifecycle: result.lifecycle,
  });
  const diagnostic = `Shell subprocess failed: ${details}\nstdout:\n${result.stdout ?? ''}\nstderr:\n${result.stderr ?? ''}`;
  if (result.error) throw new Error(diagnostic, { cause: result.error });
  assert.equal(result.status, 0, diagnostic);
}
