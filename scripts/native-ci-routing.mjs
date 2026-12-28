import { appendFileSync, readFileSync } from 'node:fs';
import { matchesGlob, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { detectCodeqlChanges } from './codeql-routing.mjs';

const shared = [
  '.nvmrc', 'scripts/native-ci-routing.mjs', 'scripts/codeql-routing.mjs',
  'docs/.vitepress/{native-ci-routing,ci-routing,codeql-routing}.test.mjs',
];

const checkpoint = [
  '.github/workflows/privacy-review.yml', 'privacy/**', 'scripts/privacy_review*.py',
  '**/*erasure*',
  'crates/orkworksd/src/privacy_authority{.rs,/**}',
];

const listener = [
  '.github/workflows/codex-listener-proof.yml', '.cargo/**', 'rust-toolchain*',
  'scripts/check-ollama-route-policy.sh', 'scripts/test-ollama-write-admission.sh',
  'apps/desktop/package.json',
  'apps/desktop/electron/{settingsMemory,privacyAuthority,sidecarClient,peonSelectionTransaction,privateCaptureExport,providerTypes,appearance}.ts',
  'apps/desktop/tests/fixtures/{privateCaptureExportNative,peonSettingsRecovery}.ts',
  'crates/orkworksd/{Cargo.toml,Cargo.lock,build.rs}', 'crates/orkworksd/.cargo/**',
  'crates/orkworksd/tests/{listener_identity*,peon_capture_export*,fixtures/**}',
  'crates/orkworksd/src/{main,process_job,procfs,durable_file,held_dir,peon,image_context}.rs',
  'crates/orkworksd/src/{harness,probe_process,privacy_authority,peon_evaluation_capture,workflow_observations,providers,workspace_runtime,test_support}{.rs,/**}',
  'crates/orkworksd/src/http/**',
  'crates/orkworksd/src/runtime/{mod.rs,codex*,codex*/**,peon_runtime.rs,peon_runtime/**}',
];

export function selectNativeChecks({ paths, complete, forceFull }) {
  if (forceFull || complete !== true || !Array.isArray(paths) || !paths.length ||
      paths.some(path => typeof path !== 'string' || !path || path.includes('\\') ||
        path.split('/').some(part => !part || part === '.' || part === '..'))) {
    return { checkpoint: true, listener: true };
  }
  const touches = patterns => paths.some(path => patterns.some(pattern => matchesGlob(path, pattern)));
  const routingChanged = touches(shared);
  return { checkpoint: routingChanged || touches(checkpoint), listener: routingChanged || touches(listener) };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const event = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, 'utf8'));
  const changes = detectCodeqlChanges(process.env.GITHUB_EVENT_NAME, event, process.env.GITHUB_SHA);
  const checks = selectNativeChecks(changes);
  // The privacy workflow filters out title/body edits before routing. Recheck
  // retargets and edits without change details, even if the paths look unrelated.
  if (event.action === 'edited') checks.checkpoint = true;
  appendFileSync(process.env.GITHUB_OUTPUT, `checkpoint=${checks.checkpoint}\nlistener=${checks.listener}\n`);
  console.log(JSON.stringify(checks));
}
