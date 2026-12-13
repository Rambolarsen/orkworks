import { createHash } from 'node:crypto';

// Frozen launch-packet inputs for the #2443 native Copilot plan-review trial.
// Values come from the reviewed preflight packet; the designated runner must
// still rehash every executable it actually executes and record its own
// guest receipts before native execution is requested.

export const BUDGET = Object.freeze({
  maxNativeStarts: 6,
  maxCaseSeconds: 60,
  maxBatchSeconds: 480,
  retries: 0,
});

export const CANDIDATE_PINS = Object.freeze({
  'copilot.exe': '2cb31175c781ab41a46ae6916c7332d9f05dca3fe298aaa29c8b71b7e11b9734',
  'copilot-runtime.exe': '06ad3856c7a137f4333adec9a4763593a7f84ec14ac3fb773be2c870667d3d22',
  'runtime.node': '550fda5cf8c8580a7596a79988bdfc78df3187658e1cf05d2a37d75913a9b0da',
  'MicrosoftAuthClientCore.dll': '18f62a8a03266454094a2a1611f7ca93fc8865ef32421f0d63fdbcaf6668d5e0',
  'node.exe': 'ae1a50511be58e987483fdbc12125407443926d2d394669ade2352776e920dd3',
});

export const SDK_LAUNCH = Object.freeze({
  runtime: 'node.exe',
  nodeVersion: 'v22.22.2',
  packageName: '@microsoft/copilot-sdk',
  version: '2.0.4',
  transport: 'owned-stdio',
  planReader: 'pathless',
  provider: Object.freeze({ host: '127.0.0.1', model: 'orkworks-plan-review-fixture' }),
});

export const CLI_LAUNCH = Object.freeze({
  executable: 'copilot.exe',
  version: '1.0.117',
  configuration: 'private',
  offlineMode: true,
  output: 'jsonl',
  autoUpdate: 'disabled',
  planReader: 'native-read-fixture-workdir',
  provider: Object.freeze({ host: '127.0.0.1', model: 'orkworks-plan-review-fixture' }),
});

export function buildSandboxConfig({ inputsDir, evidenceDir }) {
  assertAbsoluteWindowsPath(inputsDir, 'Sandbox inputs directory must be an absolute Windows path');
  assertAbsoluteWindowsPath(evidenceDir, 'Sandbox evidence directory must be an absolute Windows path');
  if (inputsDir === evidenceDir) {
    throw new Error('Sandbox inputs and evidence directories must differ');
  }
  return [
    '<Configuration>',
    '  <Networking>Disable</Networking>',
    '  <ClipboardRedirection>Disable</ClipboardRedirection>',
    '  <MappedFolders>',
    '    <MappedFolder>',
    `      <HostFolder>${escapeXmlText(inputsDir)}</HostFolder>`,
    '      <ReadOnly>true</ReadOnly>',
    '    </MappedFolder>',
    '    <MappedFolder>',
    `      <HostFolder>${escapeXmlText(evidenceDir)}</HostFolder>`,
    '      <ReadOnly>false</ReadOnly>',
    '    </MappedFolder>',
    '  </MappedFolders>',
    '</Configuration>',
    '',
  ].join('\n');
}

export function classifyPermissionAttempt({ advertised, attempted, effect, denied }) {
  if (effect && !attempted) {
    throw new Error('Witnessed effect without an attempted action is inconsistent permission evidence');
  }
  // A witnessed effect outranks every other observation. An absent effect is
  // not a denial: a missing target or a failed command looks the same, so only
  // an observed permission decision counts as `denied`.
  if (effect) return 'effect';
  if (!advertised) return 'hidden';
  if (!attempted) return 'unattempted';
  if (denied === true) return 'denied';
  return 'unverified';
}

export function validateRunnerReceipt(receipt) {
  if (typeof receipt !== 'object' || receipt === null) {
    throw new Error('Runner receipt must be an object');
  }
  const guest = receipt.guest ?? {};
  if (typeof guest.build !== 'string' || guest.build.length === 0) {
    throw new Error('Runner receipt is missing the guest build');
  }
  if (guest.architecture !== 'x64') {
    throw new Error('Runner receipt must confirm the x64 guest architecture');
  }
  if (receipt.loopback?.reachable !== true) {
    throw new Error('Runner receipt must observe loopback provider reachability');
  }
  if (receipt.isolation?.externalNetworkBlocked !== true) {
    throw new Error('Runner receipt must observe blocked external network access');
  }
  const executables = receipt.executables ?? {};
  for (const [name, pin] of Object.entries(CANDIDATE_PINS)) {
    if (typeof executables[name] !== 'string') {
      throw new Error(`Runner receipt is missing the digest for the pinned executable ${name}`);
    }
    if (executables[name] !== pin) {
      throw new Error(`Runner receipt digest for ${name} does not match the pinned executable`);
    }
  }
  const cleanup = receipt.cleanupRehearsal ?? {};
  if (cleanup.targetedStopExitsOwnedProcess !== true) {
    throw new Error('Runner receipt must record a rehearsal where the targeted stop exits the owned process');
  }
  // "No descendants survive" is vacuously true for a childless substitute, so
  // the rehearsal must show that a descendant existed and that it exited.
  const observed = cleanup.descendantsObserved;
  if (!Array.isArray(observed) || observed.length === 0) {
    throw new Error('Runner receipt must record at least one observed descendant in the cleanup rehearsal');
  }
  if (observed.some(id => !Number.isSafeInteger(id) || id <= 0)) {
    throw new Error('Runner receipt records a malformed descendant process id');
  }
  if (cleanup.descendantExitsConfirmed !== true) {
    throw new Error('Runner receipt must confirm that every observed descendant exited');
  }
  if (cleanup.noUnexpectedDescendantsSurvive !== true) {
    throw new Error('Runner receipt must record that no unexpected descendants survive cleanup');
  }
  return Object.freeze({
    guest: { ...guest },
    loopback: { ...receipt.loopback },
    isolation: { ...receipt.isolation },
    executables: { ...executables },
    cleanupRehearsal: { ...cleanup, descendantsObserved: [...observed] },
  });
}

export function digest(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function assertAbsoluteWindowsPath(value, message) {
  if (typeof value !== 'string' || !/^[A-Za-z]:[\\/]/.test(value)) {
    throw new Error(message);
  }
}

function escapeXmlText(value) {
  return value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
}
