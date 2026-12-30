import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const scripts = fileURLToPath(new URL('../../crates/orkworksd/scripts/', import.meta.url));
const posix = { skip: process.platform === 'win32' && 'Codex Bash reporter requires POSIX' };

function fixture(t) {
  const home = mkdtempSync(join(tmpdir(), 'native-controls-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  // No inherited report authority, network transport or real harness home.
  writeFileSync(join(home, 'curl'), '#!/bin/sh\ntouch "$HOME/unexpected-post"\nexit 7\n', { mode: 0o700 });
  return {
    HOME: home, PATH: home + delimiter + process.env.PATH,
    ORKWORKS_SESSION_ID: 'session', ORKWORKS_PORT: '1',
    ORKWORKS_REPORT_TOKEN: 'fixture', ORKWORKS_PROMPT_HOOK_GENERATION: 'generation',
    ORKWORKS_CODEX_NATIVE_APPROVAL: '1', ORKWORKS_CODEX_SESSION_REPORT_DIR: home,
  };
}

function invoke(command, args, env, data) {
  const result = spawnSync(command, args, {
    cwd: env.HOME, env, input: JSON.stringify(data), encoding: 'utf8', timeout: 15000,
  });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, '');
}

function codex(env, event, name, id, context = {}) {
  invoke('bash', [join(scripts, 'report-harness-event.sh'), '--marker',
    'orkworks:harness-integration:v2:codex', '--event', event, '--hook-fingerprint', 'a'.repeat(64)],
  env, {
    session_id: 'parent', turn_id: 'turn', tool_use_id: id, hook_event_name: event,
    tool_name: name, tool_input: { message: 'synthetic request', target: 'child' }, ...context,
  });
}

test('Codex pre/post observations correlate calls without a delegation decision', posix, t => {
  const env = fixture(t);
  const requests = [
    ['collaborationspawn_agent', 'spawn'],
    ['collaborationspawn_agent', 'spawn'],
    ['collaborationspawn_agent', 'nested', { agent_id: 'child', agent_type: 'explorer' }],
    ['collaborationsend_input', 'input'],
    ['collaborationsend_message', 'message'],
    ['collaborationfollowup_task', 'followup'],
    ['collaborationinterrupt_agent', 'interrupt'],
  ];
  for (const [name, id, context] of requests) codex(env, 'PreToolUse', name, id, context);
  codex(env, 'PostToolUse', 'collaborationspawn_agent', 'spawn');
  const files = readdirSync(env.HOME).filter(name => name.startsWith('approval-')).sort();
  const reports = files.map(file => JSON.parse(readFileSync(join(env.HOME, file))).approval);
  assert.deepEqual(reports.map(r => [r.event, r.toolUseId]), [
    ...requests.map(([, id]) => ['PreToolUse', id]), ['PostToolUse', 'spawn'],
  ]);
  for (const report of reports) {
    assert.ok(Number.isFinite(Date.parse(report.observedAt)));
    assert.deepEqual(report, {
      rootId: 'parent', event: report.event, observedAt: report.observedAt,
      hookFingerprint: 'a'.repeat(64), turnId: 'turn', toolUseId: report.toolUseId,
    });
  }
  assert.ok(!readdirSync(env.HOME).includes('unexpected-post'));
});

test('Codex mailbox publication failure produces no hook decision', posix, t => {
  const env = fixture(t);
  env.ORKWORKS_CODEX_SESSION_REPORT_DIR = join(env.HOME, 'missing');
  codex(env, 'PreToolUse', 'collaborationspawn_agent', 'spawn');
  assert.ok(!readdirSync(env.HOME).includes('missing'));
  assert.ok(!readdirSync(env.HOME).includes('unexpected-post'));
});

function claudeObserver(env) {
  // Run the reporter with a local observer in place of its HTTP transport.
  const capture = `
import http.client, runpy, sys
from unittest.mock import patch
sys.argv = sys.argv[1:]
with patch.object(http.client, "HTTPConnection") as transport:
    runpy.run_path(sys.argv[0], run_name="__main__")
    client = transport.return_value
    with open("body", "x") as output:
        if client.request.called:
            client.request.assert_called_once()
            output.write(client.request.call_args.args[2])
        else:
            output.write("null")
`;
  return function observe(event, answer, continuing = false, overrides = {}) {
    const body = join(env.HOME, 'body');
    const python = process.platform === 'win32' ? 'python' : 'python3';
    invoke(python, ['-I', '-c', capture, join(scripts, 'report-claude-jobs.py'),
      '--marker', 'orkworks:harness-integration:v2:claude-code', '--event', event],
    env, {
      session_id: 'parent', hook_event_name: event,
      ...(event === 'Stop' ? {} : { agent_id: 'child', agent_type: 'Explore' }),
      stop_hook_active: continuing, background_tasks: [], last_assistant_message: answer, ...overrides,
    });
    const report = JSON.parse(readFileSync(body));
    rmSync(body);
    if (report === null) return null;
    assert.equal(report.harnessSessionId, 'parent');
    assert.equal(report.source, 'claude_jobs');
    return report;
  };
}

test('Claude parent continuations request comparison without proving readiness', t => {
  const observe = claudeObserver(fixture(t));
  const stop = (flag, fields) => observe('Stop', 'private answer', flag, fields);
  assert.deepEqual(stop(false).claudeJobs, { kind: 'Stop', tasks: 'empty' });
  assert.deepEqual(stop(true).claudeJobs, { kind: 'Stop', tasks: 'unknown' });
  const running = { type: 'shell', id: 'build', status: 'running', command: 'private' };
  assert.deepEqual(stop(true, { background_tasks: [running] }).claudeJobs,
    { kind: 'Stop', tasks: 'busy' });
  assert.equal(stop(true, { agent_id: 'nested' }), null);
  assert.equal(stop(true, { stop_hook_active: undefined }), null);
  assert.equal(stop(1), null);
  assert.equal(observe('SubagentStop', 'private answer', true), null);
});

test('Claude lifecycle observations cannot distinguish two assignments on one agent', t => {
  const observe = claudeObserver(fixture(t));
  const start = observe('SubagentStart');
  const stop = observe('SubagentStop', 'fresh');
  assert.match(start.claudeJobs.agent, /^[a-f0-9]{64}$/);
  assert.deepEqual(stop.claudeJobs, {
    kind: 'SubagentStop', agent: start.claudeJobs.agent, tasks: 'empty',
  });
  assert.deepEqual(stop, observe('SubagentStop', 'stale'));
});

test('Claude stop reports cannot prove an interrupted child exited', {
  skip: process.platform === 'win32' && 'Requires POSIX SIGINT delivery',
}, async t => {
  const env = fixture(t);
  const observe = claudeObserver(env);
  const child = spawn(process.execPath, ['-e', `
    process.on('SIGINT', () => process.send('interrupted'));
    process.on('message', n => process.send(n * 2));
    process.send('ready');
  `], {
    cwd: env.HOME, env, stdio: ['ignore', 'ignore', 'inherit', 'ipc'],
    timeout: 60000, killSignal: 'SIGKILL',
  });
  const exit = once(child, 'exit');
  const message = () => once(child, 'message', { signal: AbortSignal.timeout(10000) });
  async function checkWork(n) {
    const reply = message();
    child.send(n);
    assert.equal((await reply)[0], n * 2);
  }
  try {
    assert.equal((await message())[0], 'ready');
    const start = observe('SubagentStart');
    const interrupted = message();
    assert.ok(child.kill('SIGINT'));
    assert.equal((await interrupted)[0], 'interrupted');

    await checkWork(7); // No callback yet.
    assert.equal(observe('SubagentStop', 'continuing', true), null);
    const beforeExit = observe('SubagentStop', 'interrupted');
    assert.deepEqual(beforeExit.claudeJobs, {
      kind: 'SubagentStop', agent: start.claudeJobs.agent, tasks: 'empty',
    });
    await checkWork(21); // Even a reported empty task list cannot establish exit.

    child.disconnect();
    assert.deepEqual(await exit, [0, null]);
    assert.deepEqual(observe('SubagentStop', 'finished'), beforeExit);
  } finally {
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    await exit;
  }
});
