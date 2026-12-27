import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const scripts = dirname(fileURLToPath(import.meta.url));
const windows = process.platform === 'win32';

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'orkworks windows verify '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, 'scripts'));
  const entry = join(root, 'scripts', 'verify-windows.ps1');
  if (existsSync(join(scripts, 'verify-windows.ps1'))) {
    copyFileSync(join(scripts, 'verify-windows.ps1'), entry);
  }
  const expected = process.versions.node.split('.')[0];
  writeFileSync(join(root, '.nvmrc'), expected + '\n');
  writeFileSync(join(root, 'scripts', 'verify-repo.sh'), [
    '#!/usr/bin/env bash',
    'set -euo pipefail',
    'printf "%s\\n" "$@" > verifier-args',
    'node --version > verifier-node',
    'node -p process.execPath > verifier-path',
    'exit "${VERIFY_WINDOWS_TEST_EXIT:-0}"',
    '',
  ].join('\n'));
  const env = { ...process.env };
  const auto = (...args) => spawnSync('powershell.exe', [
    '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
    '-File', entry, ...args,
  ], { cwd: root, encoding: 'utf8', env });
  const run = (...args) => auto('-NodeDirectory', dirname(process.execPath), ...args);
  return { root, expected, run, auto, env };
}

function discoveryFixture(t) {
  const f = fixture(t);
  const wrong = join(f.root, 'wrong node');
  mkdirSync(wrong);
  writeFileSync(join(wrong, 'node'), '#!/bin/sh\necho v0.1.0\n');
  const system = join(process.env.SystemRoot, 'System32');
  for (const key of Object.keys(f.env)) {
    if (['PATH', 'NVM_HOME', 'FNM_DIR', 'VOLTA_HOME'].includes(key.toUpperCase())) delete f.env[key];
  }
  f.env.PATH = [wrong, system, join(system, 'WindowsPowerShell', 'v1.0')].join(';');
  f.env.NVM_HOME = join(f.root, 'nvm');
  f.env.FNM_DIR = join(f.root, 'fnm');
  f.env.VOLTA_HOME = join(f.root, 'volta');
  function install(name, home = f.env.NVM_HOME) {
    const dir = join(home, name);
    mkdirSync(dir, { recursive: true });
    copyFileSync(process.execPath, join(dir, 'node.exe'));
    return dir;
  }
  const fnm = version => install(join('node-versions', 'v' + version, 'installation'), f.env.FNM_DIR);
  const volta = version => install(join('tools', 'image', 'node', version), f.env.VOLTA_HOME);
  return { ...f, install, fnm, volta };
}

function checkSelection(f, result, dir) {
  assert.equal(result.status, 0, result.stdout + result.stderr);
  const selected = readFileSync(join(f.root, 'verifier-path'), 'utf8').trim();
  // Windows TEMP may use an 8.3 alias while Node reports the long path.
  assert.equal(realpathSync.native(selected), realpathSync.native(join(dir, 'node.exe')));
  assert.ok(result.stdout.includes(selected), result.stdout);
  assert.ok(result.stdout.includes(process.version), result.stdout);
}

test('an incompatible default falls back in PATH order before nvm', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  const first = f.install('path one');
  f.env.PATH += ';' + first + ';' + dirname(process.execPath);
  f.install('v' + f.expected + '.99.0');
  checkSelection(f, f.auto('-Surface', 'docs', '-PrerequisitesOnly'), first);
});

test('a compatible active Node is kept and reported', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  f.env.PATH = dirname(process.execPath) + ';' + f.env.PATH;
  checkSelection(f, f.auto('-Surface', 'docs', '-PrerequisitesOnly'), dirname(process.execPath));
});

test('nvm fallback prefers the highest numeric matching version', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  f.install('v' + f.expected + '.9.0');
  const latest = f.install('v' + f.expected + '.10.0');
  f.fnm(f.expected + '.11.0');
  checkSelection(f, f.auto('-Surface', 'docs', '-PrerequisitesOnly'), latest);
});

test('fnm uses its newest matching installation before Volta', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  f.fnm(f.expected + '.9.0');
  const latest = f.fnm(f.expected + '.10.0');
  f.volta(f.expected + '.11.0');
  checkSelection(f, f.auto('-Surface', 'docs', '-PrerequisitesOnly'), latest);
});

test('Volta skips incomplete fnm installs and selects the newest matching image', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  mkdirSync(join(f.env.FNM_DIR, 'node-versions', 'v' + f.expected + '.1.0'), { recursive: true });
  f.volta(f.expected + '.9.0');
  const latest = f.volta(f.expected + '.10.0');
  f.volta(f.expected + '.11.0-rc.1');
  checkSelection(f, f.auto('-Surface', 'docs', '-PrerequisitesOnly'), latest);
});

test('no matching installation stops before preparation and suggests an override', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  f.fnm('0.1.0');
  f.volta(f.expected + '.1.0');
  f.env.VOLTA_HOME = 'volta'; // Ignore relative roots even when they resolve inside the checkout.
  const result = f.auto('-Surface', 'docs', '-PrepareDependencies');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /v0\.1\.0.*-NodeDirectory/);
  assert.equal(existsSync(join(f.root, 'verifier-args')), false);
});

test('explicit Node takes priority over compatible PATH and nvm alternatives', { skip: !windows }, t => {
  const f = discoveryFixture(t);
  f.env.PATH = f.install('v' + f.expected + '.1.0') + ';' + f.env.PATH;
  checkSelection(f, f.run('-Surface', 'docs', '-PrerequisitesOnly'), dirname(process.execPath));
});

test('Windows wrapper selects the pinned Node and forwards the verification scope', { skip: !windows }, t => {
  const f = fixture(t);
  const result = f.run('-Surface', 'docs', '-PrerequisitesOnly');
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(f.root, 'verifier-args'), 'utf8').replace(/\r/g, ''), '--docs\n--prerequisites-only\n');
  assert.match(readFileSync(join(f.root, 'verifier-node'), 'utf8'), new RegExp('^v' + f.expected + '\\.'));
});

test('Windows wrapper rejects the wrong Node major before running verification', { skip: !windows }, t => {
  const f = fixture(t);
  const wrong = String(Number(f.expected) + 1);
  writeFileSync(join(f.root, '.nvmrc'), wrong + '\n');
  const result = f.run('-Surface', 'docs', '-PrerequisitesOnly');
  assert.notEqual(result.status, 0);
  assert.match(result.stdout + result.stderr, new RegExp('Node ' + wrong + ' is required'));
  assert.equal(existsSync(join(f.root, 'verifier-args')), false);
});

test('Windows wrapper preserves the verifier exit status', { skip: !windows }, t => {
  const f = fixture(t);
  f.env.VERIFY_WINDOWS_TEST_EXIT = '73';
  const result = f.run('-Surface', 'desktop');
  assert.equal(result.status, 73, result.stdout + result.stderr);
});

for (const status of [0, 73]) {
  test('Windows wrapper preserves merged Cargo progress and exit ' + status, { skip: !windows }, t => {
    const f = fixture(t);
    writeFileSync(join(f.root, 'scripts', 'verify-repo.sh'), [
      'echo "Compiling fixture" >&2',
      'echo "Verifier continued"',
      'if [ "$VERIFY_WINDOWS_TEST_EXIT" != 0 ]; then echo "Build failed" >&2; fi',
      'exit "$VERIFY_WINDOWS_TEST_EXIT"',
      '',
    ].join('\n'));
    const result = spawnSync('powershell.exe', [
      '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command',
      [
        "$ErrorActionPreference = 'Stop'",
        '& .\\scripts\\verify-windows.ps1 -NodeDirectory $env:TEST_NODE_DIR -Surface rust 2>&1 | ForEach-Object { $_.ToString() }',
        "if ($ErrorActionPreference -ne 'Stop') { exit 99 }",
        'exit $LASTEXITCODE',
      ].join('; '),
    ], {
      cwd: f.root, encoding: 'utf8',
      env: { ...f.env, TEST_NODE_DIR: dirname(process.execPath), VERIFY_WINDOWS_TEST_EXIT: String(status) },
    });
    assert.equal(result.status, status, result.stdout + result.stderr);
    assert.match(result.stdout, /Compiling fixture/);
    assert.match(result.stdout, /Verifier continued/);
    if (status) assert.match(result.stdout, /Build failed/);
  });
}

function preparationFixture(t, pnpmVersion = '12.18.0') {
  const f = fixture(t);
  mkdirSync(join(f.root, 'docs'));
  mkdirSync(join(f.root, 'apps', 'desktop'), { recursive: true });
  const bin = join(f.root, 'bin');
  mkdirSync(bin);
  for (const dir of ['docs', 'apps/desktop']) {
    writeFileSync(join(f.root, dir, 'package.json'), JSON.stringify({ packageManager: 'pnpm@12.18.0' }));
  }
  writeFileSync(join(bin, 'pnpm'), [
    '#!/usr/bin/env bash',
    `if [ "$1" = "--version" ]; then echo ${pnpmVersion}; exit 0; fi`,
    'printf "%s\\n" "$*" >> prepared',
    '',
  ].join('\n'));
  writeFileSync(join(f.root, 'scripts', 'sync-repo-skills.mjs'),
    'import { writeFileSync } from "node:fs"; writeFileSync("skills-synced", "yes");\n');
  return {
    ...f,
    bin,
    prepare: (scope) => f.run('-Surface', scope, '-PrepareDependencies', '-PrerequisitesOnly', '-PnpmDirectory', bin),
  };
}

test('explicit dependency preparation is scoped to docs and synchronizes skills', { skip: !windows }, t => {
  const f = preparationFixture(t);
  const result = f.prepare('docs');
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(f.root, 'docs', 'prepared'), 'utf8').trim(), 'install --frozen-lockfile');
  assert.equal(existsSync(join(f.root, 'apps', 'desktop', 'prepared')), false);
  assert.equal(existsSync(join(f.root, 'skills-synced')), true);
});

test('Rust dependency preparation installs the desktop surface and rebuilds its host addon', { skip: !windows }, t => {
  const f = preparationFixture(t);
  const result = f.prepare('rust');
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(f.root, 'apps', 'desktop', 'prepared'), 'utf8').replace(/\r/g, ''), 'install --frozen-lockfile\nrebuild fs-ext\n');
  assert.equal(existsSync(join(f.root, 'docs', 'prepared')), false);
  assert.equal(existsSync(join(f.root, 'skills-synced')), true);
});

test('preparation stops before install and verification when the selected pnpm has the wrong version', { skip: !windows }, t => {
  const f = preparationFixture(t, '11.0.0');
  const result = f.prepare('desktop');
  assert.notEqual(result.status, 0);
  assert.match(result.stdout + result.stderr, /pnpm 12\.18\.0 is required/);
  assert.equal(existsSync(join(f.root, 'apps', 'desktop', 'prepared')), false);
  assert.equal(existsSync(join(f.root, 'skills-synced')), false);
  assert.equal(existsSync(join(f.root, 'verifier-args')), false);
});

test('an explicitly selected Node must be the executable actually used by Git Bash', { skip: !windows }, t => {
  const f = preparationFixture(t);
  writeFileSync(join(f.bin, 'node'), [
    '#!/usr/bin/env bash',
    `if [ "$1" = "--version" ]; then echo v${f.expected}.0.0; else echo C:/other/node.exe; fi`,
    '',
  ].join('\n'));
  const result = f.run('-Surface', 'docs', '-PrerequisitesOnly', '-PnpmDirectory', f.bin);
  assert.notEqual(result.status, 0);
  assert.match(result.stdout + result.stderr, /Git Bash resolved a different Node executable/);
  assert.equal(existsSync(join(f.root, 'verifier-args')), false);
});

function pythonDirectory() {
  const python = spawnSync('python', ['-c', 'import sys; print(sys.executable)'], { encoding: 'utf8' });
  assert.equal(python.status, 0, python.stderr);
  return dirname(python.stdout.trim());
}

test('Rust scope supplies python3 through the selected Windows Python', { skip: !windows }, t => {
  const f = fixture(t);
  writeFileSync(join(f.root, 'scripts', 'verify-repo.sh'), [
    '#!/usr/bin/env bash',
    'set -euo pipefail',
    'python3 -c "import sys; print(sys.version_info.major)" > python-major',
    'printf "%s\\n" "$@" > verifier-args',
    '',
  ].join('\n'));
  const result = f.run('-Surface', 'rust', '-PrerequisitesOnly', '-PythonDirectory', pythonDirectory());
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(f.root, 'python-major'), 'utf8').trim(), '3');
  assert.equal(readFileSync(join(f.root, 'verifier-args'), 'utf8').replace(/\r/g, ''), '--rust\n--prerequisites-only\n');
});

function prerequisiteFixture(t, pnpmVersion) {
  const f = discoveryFixture(t);
  const selected = f.fnm(f.expected + '.1.0');
  f.volta(f.expected + '.2.0');
  for (const name of ['verify-repo.sh', 'verify-prerequisites.cjs', 'sync-repo-skills.mjs']) {
    copyFileSync(join(scripts, name), join(f.root, 'scripts', name));
  }
  mkdirSync(join(f.root, 'skills', 'sample'), { recursive: true });
  writeFileSync(join(f.root, 'skills', 'sample', 'SKILL.md'), '# Sample\n');
  const sync = spawnSync(process.execPath, ['scripts/sync-repo-skills.mjs'], { cwd: f.root, encoding: 'utf8' });
  assert.equal(sync.status, 0, sync.stdout + sync.stderr);

  const docs = join(f.root, 'docs');
  mkdirSync(join(docs, 'validation'), { recursive: true });
  copyFileSync(join(scripts, '../docs/validation/python-command.mjs'), join(docs, 'validation/python-command.mjs'));
  mkdirSync(join(docs, 'node_modules', 'yaml'), { recursive: true });
  writeFileSync(join(docs, 'package.json'), JSON.stringify({ packageManager: 'pnpm@12.18.0', dependencies: { yaml: '*' } }));
  writeFileSync(join(docs, 'node_modules', 'yaml', 'package.json'), '{"name":"yaml"}');
  writeFileSync(join(docs, 'pnpm-lock.yaml'), '# local edits\n');

  if (pnpmVersion) {
    // Model standalone pnpm writing the lockfile on an unguarded version probe.
    writeFileSync(join(f.root, 'pnpm'), [
      '#!/bin/sh',
      'if [ "$*" != --version ]; then echo "$*" >> prepared; exit 78; fi',
      'if [ "$pnpm_config_pm_on_fail" != ignore ]; then echo switched >> pnpm-lock.yaml; fi',
      'echo ' + pnpmVersion,
      '',
    ].join('\n'));
    f.env.PATH += ';' + f.root;
  }
  return { ...f, selected, docs };
}

for (const [scenario, pnpmVersion, withPython, diagnostic] of [
  ['compatible tools', '12.18.0', true, null],
  ['missing Python', '12.18.0', false, /Python 3 is required.*python to PATH.*python --version/],
  ['missing pnpm', null, true, /working pnpm command.*12\.18\.0.*docs\/package\.json.*PATH/],
  ['wrong pnpm', '11.0.0', true, /pnpm 12\.18\.0 is required.*current pnpm is 11\.0\.0.*Activate or install/],
]) {
  test('Windows prerequisites only with incompatible active Node and ' + scenario, { skip: !windows }, t => {
    const f = prerequisiteFixture(t, pnpmVersion);
    const args = ['-Surface', 'docs', '-PrerequisitesOnly'];
    if (withPython) args.push('-PythonDirectory', pythonDirectory());

    const snapshot = () => new Map(readdirSync(f.docs, { recursive: true, withFileTypes: true })
      .filter(entry => entry.isFile())
      .map(entry => join(entry.parentPath, entry.name))
      .map(path => [path, readFileSync(path)]));
    const before = snapshot();
    const result = f.auto(...args);
    assert.deepEqual(snapshot(), before);
    const output = result.stdout + result.stderr;
    const selected = result.stdout.match(/\[verify-windows\] Node \S+ \((.+)\)/);
    assert.ok(selected, output);
    assert.equal(realpathSync.native(selected[1]), realpathSync.native(join(f.selected, 'node.exe')));
    if (diagnostic) {
      assert.equal(result.status, 1, output);
      assert.match(result.stderr, diagnostic);
    } else {
      assert.equal(result.status, 0, output);
      assert.match(result.stdout, /prerequisites passed \(docs\)/);
    }
  });
}
