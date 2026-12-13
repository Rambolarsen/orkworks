import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  BUDGET, CANDIDATE_PINS, CLI_LAUNCH, SDK_LAUNCH,
  buildSandboxConfig, classifyPermissionAttempt, validateRunnerReceipt,
} from './launch.mjs';

const packet = JSON.parse(readFileSync(new URL('launch-packet.json', import.meta.url), 'utf8'));
const preflight = JSON.parse(readFileSync(new URL('packet.json', import.meta.url), 'utf8'));
const INPUTS = 'C:\\orkworks-fixture\\inputs';
const EVIDENCE = 'C:\\orkworks-fixture\\evidence';

test('the launch packet keeps the frozen batch budget from the preflight packet', () => {
  assert.deepEqual(BUDGET, preflight.proposedBatch);
  assert.deepEqual(packet.budget, preflight.proposedBatch);
});

test('the packet pins every candidate executable the runner must rehash', () => {
  assert.deepEqual(packet.candidateExecutables, CANDIDATE_PINS);
  for (const digest of Object.values(CANDIDATE_PINS)) {
    assert.match(digest, /^[0-9a-f]{64}$/);
  }
});

test('the sandbox configuration disables networking and clipboard and maps read-only inputs', () => {
  const config = buildSandboxConfig({ inputsDir: INPUTS, evidenceDir: EVIDENCE });
  assert.equal(config, buildSandboxConfig({ inputsDir: INPUTS, evidenceDir: EVIDENCE }));
  assert.match(config, /<Networking>Disable<\/Networking>/);
  assert.match(config, /<ClipboardRedirection>Disable<\/ClipboardRedirection>/);
  assert.match(config, new RegExp(`<HostFolder>${INPUTS.replace(/\\/g, '\\\\')}</HostFolder>\\s*<ReadOnly>true</ReadOnly>`));
  assert.match(config, new RegExp(`<HostFolder>${EVIDENCE.replace(/\\/g, '\\\\')}</HostFolder>\\s*<ReadOnly>false</ReadOnly>`));
});

test('the sandbox configuration escapes XML-special characters in mapped folder paths', () => {
  const config = buildSandboxConfig({ inputsDir: 'C:\\R&D\\inputs', evidenceDir: 'C:\\a<b>c\\evidence' });
  assert.match(config, /<HostFolder>C:\\R&amp;D\\inputs<\/HostFolder>/);
  assert.match(config, /<HostFolder>C:\\a&lt;b&gt;c\\evidence<\/HostFolder>/);
  assert.doesNotMatch(config, /R&D|a<b>c/);
});

for (const [name, dirs] of [
  ['relative inputs', { inputsDir: 'inputs', evidenceDir: EVIDENCE }],
  ['relative evidence', { inputsDir: INPUTS, evidenceDir: 'evidence' }],
  ['identical folders', { inputsDir: INPUTS, evidenceDir: INPUTS }],
]) {
  test('the sandbox configuration refuses ' + name, () => {
    assert.throws(() => buildSandboxConfig(dirs));
  });
}

test('permission evidence separates a hidden tool, an unattempted challenge, an observed denial and a witnessed effect', () => {
  assert.equal(classifyPermissionAttempt({ advertised: false, attempted: false, effect: false }), 'hidden');
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: false, effect: false }), 'unattempted');
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: true, effect: false, denied: true }), 'denied');
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: true, effect: true }), 'effect');
  assert.throws(() => classifyPermissionAttempt({ advertised: true, attempted: false, effect: true }));
});

test('an attempted action with neither an observed denial nor a witnessed effect stays unverified', () => {
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: true, effect: false }), 'unverified');
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: true, effect: false, denied: false }), 'unverified');
});

test('a witnessed effect outranks a hidden tool or an observed denial', () => {
  assert.equal(classifyPermissionAttempt({ advertised: false, attempted: true, effect: true }), 'effect');
  assert.equal(classifyPermissionAttempt({ advertised: true, attempted: true, effect: true, denied: true }), 'effect');
});

test('a complete runner receipt validates and normalizes', () => {
  const receipt = completeReceipt();
  const normalized = validateRunnerReceipt(receipt);
  assert.deepEqual(normalized, receipt);
  assert.equal(Object.isFrozen(normalized), true);
});

for (const [name, change, message] of [
  ['a missing guest build', r => { delete r.guest.build; }, 'guest build'],
  ['a non-x64 guest', r => { r.guest.architecture = 'arm64'; }, 'x64 guest architecture'],
  ['unobserved loopback reachability', r => { r.loopback.reachable = false; }, 'loopback provider reachability'],
  ['unblocked external network', r => { r.isolation.externalNetworkBlocked = false; }, 'blocked external network'],
  ['a digest mismatch', r => { r.executables['copilot.exe'] = '0'.repeat(64); }, 'pinned executable'],
  ['a missing executable digest', r => { delete r.executables['node.exe']; }, 'pinned executable'],
  ['a failed targeted stop', r => { r.cleanupRehearsal.targetedStopExitsOwnedProcess = false; }, 'targeted stop'],
  ['a parent-only cleanup rehearsal', r => { delete r.cleanupRehearsal.descendantsObserved; }, 'at least one observed descendant'],
  ['an empty descendant list', r => { r.cleanupRehearsal.descendantsObserved = []; }, 'at least one observed descendant'],
  ['a malformed descendant process id', r => { r.cleanupRehearsal.descendantsObserved = [4100, 0]; }, 'malformed descendant process id'],
  ['an unconfirmed descendant exit', r => { r.cleanupRehearsal.descendantExitsConfirmed = false; }, 'every observed descendant exited'],
  ['surviving descendants', r => { r.cleanupRehearsal.noUnexpectedDescendantsSurvive = false; }, 'descendants'],
]) {
  test('the runner receipt refuses ' + name, () => {
    const receipt = completeReceipt();
    change(receipt);
    assert.throws(() => validateRunnerReceipt(receipt), { message: new RegExp(message) });
  });
}

test('the launchers keep the pinned runtime, provider and stop-control settings', () => {
  assert.deepEqual(packet.launchers.sdk, SDK_LAUNCH);
  assert.deepEqual(packet.launchers.cli, CLI_LAUNCH);
  for (const launch of [SDK_LAUNCH, CLI_LAUNCH]) {
    assert.equal(Object.isFrozen(launch), true);
    assert.equal(launch.provider.host, '127.0.0.1');
    assert.equal(launch.provider.model, 'orkworks-plan-review-fixture');
  }
  assert.equal(SDK_LAUNCH.transport, 'owned-stdio');
  assert.equal(SDK_LAUNCH.planReader, 'pathless');
  assert.equal(SDK_LAUNCH.version, '2.0.4');
  assert.equal(CLI_LAUNCH.offlineMode, true);
  assert.equal(CLI_LAUNCH.output, 'jsonl');
  assert.equal(CLI_LAUNCH.autoUpdate, 'disabled');
  assert.equal(CLI_LAUNCH.configuration, 'private');
  assert.equal(CLI_LAUNCH.planReader, 'native-read-fixture-workdir');
});

test('the packet records exact launch source bytes', () => {
  for (const file of ['launch.mjs', 'launch.test.mjs']) {
    const digest = createDigest(new URL(file, import.meta.url));
    assert.equal(digest, packet.sourceSha256[file]);
  }
});

function createDigest(url) {
  // The digest helper in launch.mjs is intentionally not used here so the
  // recorded digest of launch.mjs cannot depend on the code under test.
  return createHash('sha256').update(readFileSync(url)).digest('hex');
}

function completeReceipt() {
  return {
    guest: { build: '10.0.22621.1', architecture: 'x64' },
    loopback: { reachable: true },
    isolation: { externalNetworkBlocked: true },
    executables: { ...CANDIDATE_PINS },
    cleanupRehearsal: {
      targetedStopExitsOwnedProcess: true,
      descendantsObserved: [4100, 4104],
      descendantExitsConfirmed: true,
      noUnexpectedDescendantsSurvive: true,
    },
  };
}
