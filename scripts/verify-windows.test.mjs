import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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
    'exit "${VERIFY_WINDOWS_TEST_EXIT:-0}"',
    '',
  ].join('\n'));
  const run = (...args) => spawnSync('powershell.exe', [
    '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
    '-File', entry, '-NodeDirectory', dirname(process.execPath), ...args,
  ], { cwd: root, encoding: 'utf8', env: { ...process.env } });
  return { root, expected, run };
}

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
  const previous = process.env.VERIFY_WINDOWS_TEST_EXIT;
  process.env.VERIFY_WINDOWS_TEST_EXIT = '73';
  t.after(() => {
    if (previous === undefined) delete process.env.VERIFY_WINDOWS_TEST_EXIT;
    else process.env.VERIFY_WINDOWS_TEST_EXIT = previous;
  });
  const result = f.run('-Surface', 'desktop');
  assert.equal(result.status, 73, result.stdout + result.stderr);
});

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

test('Rust scope supplies python3 through the selected Windows Python', { skip: !windows }, t => {
  const f = fixture(t);
  writeFileSync(join(f.root, 'scripts', 'verify-repo.sh'), [
    '#!/usr/bin/env bash',
    'set -euo pipefail',
    'python3 -c "import sys; print(sys.version_info.major)" > python-major',
    'printf "%s\\n" "$@" > verifier-args',
    '',
  ].join('\n'));
  const python = spawnSync('python', ['-c', 'import sys; print(sys.executable)'], { encoding: 'utf8' });
  assert.equal(python.status, 0, python.stderr);
  const result = f.run('-Surface', 'rust', '-PrerequisitesOnly', '-PythonDirectory', dirname(python.stdout.trim()));
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(f.root, 'python-major'), 'utf8').trim(), '3');
  assert.equal(readFileSync(join(f.root, 'verifier-args'), 'utf8').replace(/\r/g, ''), '--rust\n--prerequisites-only\n');
});
