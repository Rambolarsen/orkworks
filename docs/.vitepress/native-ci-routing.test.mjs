import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'yaml';
import { selectNativeChecks } from '../../scripts/native-ci-routing.mjs';

const select = (...paths) => selectNativeChecks({ paths, complete: true });
const both = { checkpoint: true, listener: true };
const neither = { checkpoint: false, listener: false };

test('only a complete, nonempty change inventory can skip native jobs', () => {
  for (const changes of [
    {}, { paths: ['README.md'], complete: false }, { complete: true, paths: [] },
    { complete: true, paths: ['README.md'], forceFull: true }, { complete: true, paths: [''] },
  ]) assert.deepEqual(selectNativeChecks(changes), both);
  for (const path of ['scripts/codeql-routing.mjs', 'scripts/native-ci-routing.mjs',
    'docs/.vitepress/native-ci-routing.test.mjs', '.nvmrc']) assert.deepEqual(select(path), both);
  assert.deepEqual(select('README.md', 'apps/desktop/src/App.vue', 'crates/orkworksd/src/git_changes.rs'), neither);
});

test('credential probes follow the controller, native helpers and erasure work', () => {
  for (const path of [
    'scripts/qualification/erasure_native.py', 'scripts/qualification/erasure_native.m',
    'scripts/qualification/erasure_native.cs', 'scripts/qualification/erasure_native_test.py',
    'privacy/erasure-recovery.md', 'scripts/erasure_model.py', '.github/workflows/privacy-review.yml',
    'crates/orkworksd/src/session_store/maintenance/tests/erasure.rs',
  ]) assert.equal(select('README.md', path).checkpoint, true, path);
  assert.deepEqual(select('scripts/qualification/erasure_native.cs'), { checkpoint: true, listener: false });
});

test('listener proof covers its native inputs, SDK, policy and desktop fixtures', () => {
  for (const path of [
    '.github/workflows/codex-listener-proof.yml', 'rust-toolchain.toml', '.cargo/config.toml',
    'scripts/check-ollama-route-policy.sh', 'scripts/test-ollama-write-admission.sh',
    ...['Cargo.lock', 'build.rs', 'Cargo.toml', 'tests/listener_identity_sdk.c',
      'tests/peon_capture_export_helper.rs', 'src/main.rs', 'src/runtime/codex_native/launch.rs',
      'src/runtime/codex_native/listener_identity.c', 'src/harness/detect.rs', 'src/probe_process.rs',
      'src/privacy_authority/ollama_route/direct_tests.rs', 'src/peon_evaluation_capture/export_worker/macos.rs',
      'src/workflow_observations/ordinary_io.rs', 'src/http/api_auth.rs', 'src/test_support/mod.rs',
    ].map(file => 'crates/orkworksd/' + file),
    ...['package.json', 'tests/fixtures/peonSettingsRecovery.ts', 'tests/fixtures/privateCaptureExportNative.ts',
      'electron/settingsMemory.ts', 'electron/providerTypes.ts', 'electron/appearance.ts',
      'electron/peonSelectionTransaction.ts', 'electron/sidecarClient.ts', 'electron/privacyAuthority.ts',
      'electron/privateCaptureExport.ts'].map(file => 'apps/desktop/' + file),
  ]) assert.equal(select('docs/a.md', path).listener, true, path);
  assert.equal(select('crates/orkworksd/src/session_application/sql_writes/foo.rs').listener, false);
  assert.equal(select('crates/orkworksd/src/runtime/claude_jobs.rs').listener, false);
});

test('both native jobs skip only after successful routing and an explicit negative decision', () => {
  for (const [name, job, check] of [
    ['privacy-review', 'native-checkpoint', 'checkpoint'],
    ['codex-listener-proof', 'macos-listener-proof', 'listener'],
  ]) {
    const workflow = parse(readFileSync(new URL('../../.github/workflows/' + name + '.yml', import.meta.url), 'utf8'));
    if (check === 'listener') {
      assert.ok('workflow_dispatch' in workflow.on);
      for (const event of ['pull_request', 'push']) assert.deepEqual(workflow.on[event], { branches: ['main'] });
      assert.match(workflow.concurrency.group, /github.run_id/);
    }
    const { route } = workflow.jobs;
    assert.equal(route.outputs[check], '${{ steps.select.outputs.' + check + ' }}');
    assert.equal(route['runs-on'], 'ubuntu-latest');
    assert.equal(route.steps[0].with['fetch-depth'], 0);
    assert.equal(route.steps[0].with['persist-credentials'], false);
    assert.equal(workflow.jobs[job].needs, 'route');
    assert.ok(route.steps.some(step => step.run === 'node scripts/native-ci-routing.mjs'));
    const condition = workflow.jobs[job].if;
    const shouldRun = new Function('needs', 'cancelled', 'return Boolean(' + condition + ')');
    for (const [result, output, expected] of [
      ['success', 'false', false], ['success', 'true', true], ['success', undefined, true],
      ['failure', 'false', true], ['skipped', undefined, false],
    ]) {
      const needs = { route: { result, outputs: { [check]: output } } };
      assert.equal(shouldRun(needs, () => false), expected);
      assert.equal(shouldRun(needs, () => true), false);
    }
  }
});
