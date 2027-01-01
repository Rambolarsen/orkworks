import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const scripts = dirname(fileURLToPath(import.meta.url));

function fixture(t, extraEnv = {}) {
  const root = mkdtempSync(join(tmpdir(), 'orkworks-verifier-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, contents) => {
    const target = join(root, path);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, contents);
  };
  mkdirSync(join(root, 'scripts'));
  for (const name of ['verify-repo.sh', 'verify-prerequisites.cjs', 'sync-repo-skills.mjs']) {
    if (existsSync(join(scripts, name))) copyFileSync(join(scripts, name), join(root, 'scripts', name));
  }
  write('skills/sample/SKILL.md', '# Sample\n');
  const syncSkills = () => {
    const sync = spawnSync(process.execPath, ['scripts/sync-repo-skills.mjs'], { cwd: root, encoding: 'utf8' });
    assert.equal(sync.status, 0, sync.stdout + sync.stderr);
  };
  syncSkills();
  mkdirSync(join(root, 'docs/validation'), { recursive: true });
  copyFileSync(join(scripts, '../docs/validation/python-command.mjs'), join(root, 'docs/validation/python-command.mjs'));
  write('.nvmrc', process.versions.node.split('.')[0] + '\n');
  for (const [surface, dependencies] of [
    ['apps/desktop', { 'fs-ext': '*', typescript: '*' }],
    ['docs', { yaml: '*' }],
  ]) {
    write(`${surface}/package.json`, JSON.stringify({ packageManager: 'pnpm@12.18.0', devDependencies: dependencies }));
    for (const name of Object.keys(dependencies)) {
      write(`${surface}/node_modules/${name}/package.json`, JSON.stringify({ name, main: 'index.js' }));
      write(`${surface}/node_modules/${name}/index.js`, 'module.exports = {};\n');
    }
  }
  // Stop at the first expensive operation, so continuation is observable without
  // compiling the product or modifying dependency caches.
  write(
    'bin/cargo',
    `#!/bin/sh
case "$*" in
  --version) echo "cargo 1.85.0" ;;
  "fmt --version") echo "rustfmt 1.8.0" ;;
  *) printf reached > "$VERIFIER_CARGO_MARKER"; exit 77 ;;
esac
`,
  );
  chmodSync(join(root, 'bin/cargo'), 0o755);
  write(
    'bin/pnpm',
    '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then printf "12.18.0\\n"; exit 0; fi\nprintf reached > "$VERIFIER_PNPM_MARKER"\nexit 78\n',
  );
  chmodSync(join(root, 'bin/pnpm'), 0o755);
  write('bin/python3', '#!/bin/sh\necho 3\n');
  chmodSync(join(root, 'bin/python3'), 0o755);
  const result = (...args) => {
    const childEnv = {
      ...process.env,
      DISPLAY: ':99',
      ...extraEnv,
      PATH: [join(root, 'bin'), process.env.PATH].join(delimiter),
      VERIFIER_CARGO_MARKER: join(root, 'cargo-reached'),
      VERIFIER_PNPM_MARKER: join(root, 'pnpm-reached'),
    };
    delete childEnv.NODE_TEST_CONTEXT;
    return spawnSync('bash', [join(root, 'scripts/verify-repo.sh'), ...args], {
      encoding: 'utf8',
      env: childEnv,
    });
  };
  return {
    root,
    syncSkills,
    write,
    result,
    reached: () => existsSync(join(root, 'cargo-reached')),
    pnpmReached: () => existsSync(join(root, 'pnpm-reached')),
  };
}

test('wrong Node major stops verification before Cargo with the pinned version', t => {
  const f = fixture(t);
  const expected = String(Number(process.versions.node.split('.')[0]) + 1);
  f.write('.nvmrc', expected + '\n');
  const result = f.result();
  assert.notEqual(result.status, 0);
  assert.equal(f.reached(), false, result.stdout + result.stderr);
  assert.match(result.stderr, new RegExp(`Node ${expected}`));
  assert.match(result.stderr, /\.nvmrc/);
});

for (const [surface, name] of [['apps/desktop', 'typescript'], ['docs', 'yaml']]) {
  test(`missing ${surface} dependency stops verification with scoped install guidance`, t => {
    const f = fixture(t);
    rmSync(join(f.root, surface, 'node_modules', name), { recursive: true });
    const result = f.result();
    assert.notEqual(result.status, 0);
    assert.equal(f.reached(), false, result.stdout + result.stderr);
    assert.ok(result.stderr.includes(name), result.stderr);
    assert.ok(result.stderr.includes(`pnpm --dir ${surface} install --frozen-lockfile`), result.stderr);
  });
}

test('unloadable host native module stops verification without rebuilding it', t => {
  const f = fixture(t);
  const contents = "throw Object.assign(new Error('incompatible native fixture'), {code: 'ERR_DLOPEN_FAILED'});\n";
  f.write('apps/desktop/node_modules/fs-ext/index.js', contents);
  const result = f.result();
  assert.notEqual(result.status, 0);
  assert.equal(f.reached(), false, result.stdout + result.stderr);
  assert.match(result.stderr, /fs-ext/);
  assert.match(result.stderr, /host Node/);
  assert.equal(readFileSync(join(f.root, 'apps/desktop/node_modules/fs-ext/index.js'), 'utf8'), contents);
});

test('a discoverable Python launcher that cannot run stops verification before Cargo', t => {
  const f = fixture(t);
  f.write('bin/python3', '#!/bin/sh\nexit 49\n');
  const result = f.result();
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.equal(f.reached(), false, result.stdout + result.stderr);
  assert.match(result.stderr, /python3/);
  assert.match(result.stderr, /PATH/);
});

for (const [surface, fault, diagnostic] of [
  ['--rust', `require('node:net').Server.prototype.listen = function () {
    this.emit('error', Object.assign(new Error(), { code: 'EPERM' }));
  };`, /loopback bind denied .*EPERM/],
  ['--desktop', `require('node:net').Socket.prototype.connect = function () {
    process.nextTick(() => this.emit('error', Object.assign(new Error(), { code: 'EACCES' })));
    return this;
  };`, /loopback connect denied .*EACCES/],
  ['--rust', `require('node:net').Server.prototype.listen = function () {
    throw Object.assign(new Error(), { code: 'ERR_ACCESS_DENIED' });
  };`, /loopback bind denied .*ERR_ACCESS_DENIED/],
  ['--docs', "require('node:net').Server.prototype.listen = function () {};", /loopback bind timed out/],
]) {
  test(surface + ' ' + diagnostic.source + ' stops verification before builds', t => {
    const f = fixture(t);
    const script = 'scripts/verify-prerequisites.cjs';
    f.write(script, fault + '\n' + readFileSync(join(f.root, script), 'utf8'));
    const result = f.result(surface);
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, diagnostic);
    assert.match(result.stderr, /failed: Verification prerequisites/);
    assert.doesNotMatch(result.stdout, /prerequisites passed|all repository checks passed|loopback available/);
    assert.equal(f.reached(), false);
    assert.equal(f.pnpmReached(), false);
  });
}

test('only headless Linux desktop verification requires executable xvfb-run on PATH', {
  skip: process.platform !== 'linux',
}, t => {
  const env = { DISPLAY: '' };
  const f = fixture(t, env);
  // Isolate the prerequisite process from host launchers without hiding Bash tools.
  const script = 'scripts/verify-prerequisites.cjs';
  f.write(script, "process.env.PATH = require('node:path').join(__dirname, '../bin');\n" +
    readFileSync(join(f.root, script), 'utf8'));

  const missing = f.result('--desktop');
  assert.equal(missing.status, 1, missing.stdout + missing.stderr);
  assert.match(missing.stderr, /xvfb-run.*PATH.*[Ii]nstall Xvfb.*DISPLAY/);
  assert.match(missing.stderr, /failed: Verification prerequisites/);
  assert.equal(f.pnpmReached(), false);

  for (const scope of ['--rust', '--docs']) {
    const result = f.result(scope, '--prerequisites-only');
    assert.equal(result.status, 0, result.stdout + result.stderr);
  }
  env.DISPLAY = ':1';
  const displayed = f.result('--desktop', '--prerequisites-only');
  assert.equal(displayed.status, 0, displayed.stdout + displayed.stderr);

  env.DISPLAY = undefined;
  f.write('bin/xvfb-run', '#!/bin/sh\nexit 42\n');
  const blocked = f.result('--prerequisites-only');
  assert.equal(blocked.status, 1, blocked.stdout + blocked.stderr);
  assert.match(blocked.stderr, /xvfb-run/);
  chmodSync(join(f.root, 'bin/xvfb-run'), 0o755);
  const ready = f.result('--prerequisites-only');
  assert.equal(ready.status, 0, ready.stdout + ready.stderr);
});

test('installed prerequisites continue into the unchanged verifier failure path', t => {
  const f = fixture(t);
  const result = f.result();
  assert.equal(result.status, 77, result.stdout + result.stderr);
  assert.equal(f.reached(), true);
  assert.match(result.stdout, /Rust formatting/);
  assert.doesNotMatch(result.stdout, /Rust build/);
  assert.doesNotMatch(result.stdout, /all repository checks passed/);
});

test('dry-run needs no installed dependencies and performs no expensive work', t => {
  const f = fixture(t);
  rmSync(join(f.root, 'apps'), { recursive: true });
  rmSync(join(f.root, 'docs'), { recursive: true });
  f.write('.nvmrc', '0\n');
  f.write('bin/python3', '#!/bin/sh\nexit 49\n');
  const result = f.result('--dry-run');
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(f.reached(), false);
  assert.doesNotMatch(result.stdout + result.stderr, /\[verify\] elapsed:/);
  assert.match(result.stdout, /Docs build/);
});

test('docs prerequisites diagnose a missing interpreter without searching the host PATH', t => {
  const f = fixture(t);
  const result = spawnSync(process.execPath, ['scripts/verify-prerequisites.cjs', '--surfaces', 'docs'], {
    cwd: f.root, encoding: 'utf8', env: { PATH: f.root, SystemRoot: process.env.SystemRoot },
  });
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, /Python 3.*docs/);
  assert.match(result.stderr, process.platform === 'win32' ? /python --version/ : /python3 --version/);
});

test('docs prerequisites reject the wrong interpreter before builds', t => {
  const f = fixture(t);
  if (process.platform === 'win32') {
    // Native Windows process lookup needs an executable, not a shell stub.
    copyFileSync(process.execPath, join(f.root, 'bin/python.exe'));
  } else {
    f.write('bin/python3', '#!/bin/sh\necho 2\n');
  }
  const result = f.result('--docs', '--prerequisites-only');
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, /Python 3.*docs/);
  assert.equal(f.pnpmReached(), false);
  assert.equal(f.reached(), false);
});

test('--docs checks Python without desktop dependencies or Rust tooling', t => {
  const f = fixture(t);
  rmSync(join(f.root, 'apps'), { recursive: true });
  f.write('bin/cargo', '#!/bin/sh\nexit 49\n');
  const prep = f.result('--docs', '--prerequisites-only');
  assert.equal(prep.status, 0, prep.stdout + prep.stderr);
  assert.match(prep.stdout, /prerequisites passed \(docs\)/);
  assert.equal(f.pnpmReached(), false);
  const result = f.result('--docs');
  assert.equal(result.status, 78, result.stdout + result.stderr);
  assert.equal(f.reached(), false);
  assert.match(result.stdout, /Docs build/);
  assert.doesNotMatch(result.stdout, /Rust formatting|Desktop tests/);
});

test('--desktop skips docs dependency and python3 prerequisite checks', t => {
  const f = fixture(t, { CI: '', GITHUB_ACTIONS: '' });
  assert.equal(spawnSync('git', ['init', '-q', f.root]).status, 0);
  f.write('apps/desktop/node_modules/fs-ext/index.js', `
    exports.flockSync = (fd, mode) => {
      require('node:assert/strict').equal(mode, 'exnb');
      require('node:assert/strict').ok(require('node:fs').fstatSync(fd).isFile());
    };
  `);
  rmSync(join(f.root, 'docs'), { recursive: true });
  f.write('bin/python3', '#!/bin/sh\nexit 49\n');
  f.write('bin/pnpm', '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then printf "12.18.0\\n"; exit 0; fi\nexit 79\n');
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);
  const result = f.result('--desktop');
  assert.equal(result.status, 79, result.stdout + result.stderr);
  assert.equal(f.reached(), false);
  assert.match(result.stdout, /Desktop type-check/);
  assert.doesNotMatch(result.stdout, /Rust formatting|Docs build/);
});

test('--rust skips docs dependency checks while keeping desktop and python3 checks', t => {
  const f = fixture(t);
  rmSync(join(f.root, 'docs'), { recursive: true });
  const result = f.result('--rust');
  assert.equal(result.status, 77, result.stdout + result.stderr);
  assert.equal(f.reached(), true);
  assert.match(result.stdout, /Rust formatting/);
  assert.doesNotMatch(result.stdout, /Docs build|Desktop tests/);
});

test('--changed selects only matching surfaces in a git checkout', t => {
  const f = fixture(t);
  const git = (...args) => spawnSync('git', ['-C', f.root, ...args], { encoding: 'utf8' });
  assert.equal(git('init', '-q', '-b', 'main').status, 0);
  assert.equal(git('config', 'user.name', 'Test User').status, 0);
  assert.equal(git('config', 'user.email', 'test@example.com').status, 0);
  f.write('docs/guide.md', '# Guide\n');
  assert.equal(git('add', '-A').status, 0);
  assert.equal(git('commit', '-q', '-m', 'init').status, 0);
  assert.equal(git('checkout', '-q', '-b', 'docs-only').status, 0);
  f.write('docs/guide.md', '# Guide updated\n');
  assert.equal(git('add', 'docs/guide.md').status, 0);
  assert.equal(git('commit', '-q', '-m', 'update docs').status, 0);

  const docsOnly = f.result('--changed', '--dry-run');
  assert.equal(docsOnly.status, 0, docsOnly.stdout + docsOnly.stderr);
  assert.match(docsOnly.stdout, /Docs build/);
  assert.doesNotMatch(docsOnly.stdout, /Rust build|Desktop build/);

  f.write('apps/desktop/src/demo.ts', 'export const x = 1;\n');
  const docsAndDesktop = f.result('--changed', '--dry-run');
  assert.equal(docsAndDesktop.status, 0, docsAndDesktop.stdout + docsAndDesktop.stderr);
  assert.match(docsAndDesktop.stdout, /Docs build/);
  assert.match(docsAndDesktop.stdout, /Desktop build/);
  assert.doesNotMatch(docsAndDesktop.stdout, /Rust build/);
});

// Keep verifier fixtures independent of installed packages. Reject unfamiliar CI
// syntax instead of silently losing coverage when the flat path lists change.
function ciFilters() {
  const filters = new Map();
  let paths;
  for (const line of readFileSync(join(scripts, '../.github/ci-paths.yml'), 'utf8').split(/\r?\n/)) {
    if (/^\s*(#|$)/.test(line)) continue;
    const header = /^(\w+):$/.exec(line);
    if (header) {
      assert.ok(!filters.has(header[1]), 'duplicate filter: ' + line);
      paths = [];
      filters.set(header[1], paths);
      continue;
    }
    const entry = /^  - (['"])([\w./*-]+)\1$/.exec(line);
    assert.ok(paths && entry, 'unsupported CI path entry: ' + line);
    paths.push(entry[2]);
  }
  return filters;
}

test('SQLite qualification runs feature tests for storage and its activation callers', async t => {
  const yaml = readFileSync(join(scripts, '../.github/workflows/session-storage-qualification.yml'), 'utf8').replaceAll('\r\n', '\n');
  const paths = yaml.match(/^  pull_request:\n    paths:\n((?:      - .+\n)+)/m)?.[1];
  assert.ok(paths, 'expected pull_request.paths');
  const patterns = paths.trimEnd().split('\n').map(line => {
    const entry = /^      - (['"])([\w./*-]+)\1$/.exec(line);
    assert.ok(entry, 'unsupported qualification path: ' + line);
    return entry[2];
  });
  const suite = yaml.match(/^  suite:\n((?:    .*\n|\n)+)/m)?.[1];
  assert.match(suite, /^ +cargo test .*--features sqlite-activation\b/m);

  assert.ok(patterns.some(pattern => posix.matchesGlob('scripts/qualify_session_storage.py', pattern)));
  assert.match(suite, /if: runner\.os != 'macOS'\n +run: >-\n +cargo test --locked --features sqlite-activation --no-fail-fast/);
  assert.match(suite, /id: inventory\n +if: runner\.os == 'macOS'\n +run: python3 -B scripts\/qualify_session_storage\.py inventory/);
  for (const group of ['runtime', 'remaining']) {
    assert.ok(suite.includes(`if: \${{ !cancelled() && steps.inventory.outcome == 'success' }}
        timeout-minutes: 25
        run: python3 -B scripts/qualify_session_storage.py ${group}`));
  }

  for (const [file, expected] of [
    ['session_application.rs', true],
    ['session_application/sql_writes.rs', true],
    ['session_application/sql_writes/opening/activated.rs', true],
    ['main.rs', true],
    ['session_store.rs', true],
    ['session_store/nested/input.rs', true],
    ['git_changes.rs', false],
  ]) {
    await t.test(file, () => {
      const path = 'crates/orkworksd/src/' + file;
      assert.equal(patterns.some(pattern => posix.matchesGlob(path, pattern)), expected);
    });
  }
});

test('shared CI filters are connected to workflow conditions', () => {
  const filters = ciFilters();
  for (const workflow of ['pr', 'main']) {
    const yaml = readFileSync(join(scripts, '../.github/workflows/' + workflow + '-ci.yml'), 'utf8');
    assert.match(yaml, /^ +filters: \.github\/ci-paths\.yml\s*$/m);
    const routes = workflow === 'pr' ? filters.keys() : ['desktop', 'rust'];
    for (const route of routes) {
      assert.ok(filters.get(route)?.length, 'empty CI filter: ' + route);
      assert.match(yaml, new RegExp('^ +' + route + '_changed: .*steps\\.filter\\.outputs\\.' + route + '\\b', 'm'));
      assert.match(yaml, new RegExp('^ +if: .*needs\\.changes\\.outputs\\.' + route + "_changed == 'true'", 'm'));
    }
  }
});

test('--changed covers every CI input with a corresponding local build', t => {
  const f = fixture(t);
  // These jobs exercise platform or tooling checks outside the three local builds.
  const hostedOnly = [
    'windows_brain_candidate', 'windows_brain_lifecycle', 'windows_ownership',
    'review_diagnostics', 'local_analysis', 'claude_harmless', 'native_session_app',
    'packaged_privacy', 'sdk_controller_fixture', 'workspace_reporting',
  ];
  const local = { desktop: 'Desktop', rust: 'Rust', windows_docs: 'Docs', windows_inference: 'Rust' };
  const filters = ciFilters();
  assert.deepEqual([...filters.keys()].sort(), [...Object.keys(local), ...hostedOnly].sort(),
    'classify each new CI filter by its local build or mark it hosted-only');

  // Exercise each representative path separately so broader changes cannot mask omissions.
  const inputs = new Set([...filters.values()].flat().map(pattern =>
    pattern.replaceAll('**', 'nested/input.json').replaceAll('*', 'Example')));

  // Feed one untracked path to the actual verifier without writing CI paths to disk.
  f.write('bin/git', `#!/bin/sh
case "$3" in
  rev-parse) echo main ;;
  diff) ;;
  ls-files) cat "$2/input" ;;
  *) exit 1 ;;
esac
`);
  chmodSync(join(f.root, 'bin/git'), 0o755);
  for (const path of inputs) {
    const expected = new Set();
    for (const [route, build] of Object.entries(local)) {
      if (filters.get(route).some(pattern => posix.matchesGlob(path, pattern))) expected.add(build);
    }
    // Local directory defaults include dotfiles such as apps/desktop/.npmrc.
    if (path.startsWith('apps/desktop/')) expected.add('Desktop');
    if (path.startsWith('docs/')) expected.add('Docs');
    if (path.startsWith('crates/')) expected.add('Rust');
    if (path.startsWith('docs/validation/')) expected.add('Rust');
    f.write('input', path + '\n');
    const result = f.result('--changed', '--dry-run');
    assert.equal(result.status, 0, path + result.stderr);
    assert.doesNotMatch(result.stderr, /fallback/, path);
    const builds = ['Rust', 'Desktop', 'Docs'].filter(name => result.stdout.includes(name + ' build'));
    if (/^(apps\/desktop|crates|docs)\//.test(path)) assert.deepEqual(new Set(builds), expected, path);
    else assert.deepEqual(builds, ['Rust', 'Desktop', 'Docs'], path);
  }
});

test('--changed on detached HEAD falls back to all surfaces unless --base supplies the full diff', t => {
  const f = fixture(t);
  const git = (...args) => spawnSync('git', ['-C', f.root, ...args], { encoding: 'utf8' });
  assert.equal(git('init', '-q', '-b', 'main').status, 0);
  assert.equal(git('config', 'user.name', 'Test User').status, 0);
  assert.equal(git('config', 'user.email', 'test@example.com').status, 0);
  f.write('docs/guide.md', '# Guide\n');
  assert.equal(git('add', '-A').status, 0);
  assert.equal(git('commit', '-q', '-m', 'init').status, 0);
  // Detached commit changes Desktop code, while working tree has only a docs edit.
  assert.equal(git('checkout', '-q', '--detach', 'HEAD').status, 0);
  f.write('apps/desktop/src/demo.ts', 'export const x = 1;\n');
  assert.equal(git('add', 'apps/desktop/src/demo.ts').status, 0);
  assert.equal(git('commit', '-q', '-m', 'desktop change on detached head').status, 0);
  f.write('docs/guide.md', '# Docs edit in detached worktree\n');

  const detachedNoBase = f.result('--changed', '--dry-run');
  assert.equal(detachedNoBase.status, 0, detachedNoBase.stdout + detachedNoBase.stderr);
  assert.match(detachedNoBase.stderr, /detached HEAD/i);
  assert.match(detachedNoBase.stdout, /Rust build/);
  assert.match(detachedNoBase.stdout, /Desktop build/);
  assert.match(detachedNoBase.stdout, /Docs build/);

  const detachedWithBase = f.result('--changed', '--base', 'main', '--dry-run');
  assert.equal(detachedWithBase.status, 0, detachedWithBase.stdout + detachedWithBase.stderr);
  assert.match(detachedWithBase.stdout, /Desktop build/);
  assert.match(detachedWithBase.stdout, /Docs build/);
  assert.doesNotMatch(detachedWithBase.stdout, /Rust build/);

  const detachedBadBase = f.result('--changed', '--base', 'nonexistent-ref', '--dry-run');
  assert.equal(detachedBadBase.status, 0, detachedBadBase.stdout + detachedBadBase.stderr);
  assert.match(detachedBadBase.stderr, /nonexistent-ref/);
  assert.match(detachedBadBase.stdout, /Rust build/);
  assert.match(detachedBadBase.stdout, /Desktop build/);
  assert.match(detachedBadBase.stdout, /Docs build/);
});

test('--changed falls back to all surfaces when one Git query fails while others return paths', t => {
  const f = fixture(t);
  const git = (...args) => spawnSync('git', ['-C', f.root, ...args], { encoding: 'utf8' });
  assert.equal(git('init', '-q', '-b', 'main').status, 0);
  assert.equal(git('config', 'user.name', 'Test User').status, 0);
  assert.equal(git('config', 'user.email', 'test@example.com').status, 0);
  f.write('docs/guide.md', '# Guide\n');
  assert.equal(git('add', '-A').status, 0);
  assert.equal(git('commit', '-q', '-m', 'init').status, 0);
  assert.equal(git('checkout', '-q', '-b', 'docs-only').status, 0);
  f.write('docs/guide.md', '# Guide updated\n');
  assert.equal(git('add', 'docs/guide.md').status, 0);
  assert.equal(git('commit', '-q', '-m', 'docs commit').status, 0);

  const realGit = spawnSync('bash', ['-c', 'command -v git'], { encoding: 'utf8' }).stdout.trim();
  assert.ok(realGit, 'expected git on PATH');
  for (const failOn of ['ls-files', 'diff --cached', '...HEAD']) {
    f.write(
      'bin/git',
      `#!/bin/sh\ncase "$*" in\n  *"${failOn}"*) exit 128 ;;\nesac\nexec "${realGit}" "$@"\n`,
    );
    chmodSync(join(f.root, 'bin/git'), 0o755);

    const res = f.result('--changed', '--dry-run');
    assert.equal(res.status, 0, `${failOn}: ${res.stdout}${res.stderr}`);
    assert.match(res.stderr, /fallback/i, `${failOn}: expected fallback diagnostic`);
    assert.match(res.stdout, /Rust build/, `${failOn}: expected Rust build`);
    assert.match(res.stdout, /Desktop build/, `${failOn}: expected Desktop build`);
    assert.match(res.stdout, /Docs build/, `${failOn}: expected Docs build`);
  }
});

test('--base without --changed is rejected with usage exit 2', t => {
  const f = fixture(t);
  const res = f.result('--base', 'main', '--dry-run');
  assert.equal(res.status, 2, res.stdout + res.stderr);
  assert.match(res.stderr, /--base/);
});

test('missing skill targets stop full verification before Cargo and recover offline', t => {
  const f = fixture(t);
  const target = join(f.root, '.agents/skills');
  rmSync(target, { recursive: true });
  assert.equal(f.result('--dry-run').status, 0);
  const failed = f.result();
  assert.equal(failed.status, 1, failed.stdout + failed.stderr);
  assert.match(failed.stderr, /target directory does not exist/);
  assert.match(failed.stderr, /Run `node scripts\/sync-repo-skills\.mjs`/);
  assert.equal(existsSync(target), false);
  assert.equal(f.reached(), false);
  assert.equal(f.pnpmReached(), false);

  f.syncSkills();
  const recovered = f.result();
  assert.equal(recovered.status, 77, recovered.stdout + recovered.stderr);
  assert.equal(f.reached(), true);
});

test('scoped prerequisites detect stale skills without repairing them', t => {
  const f = fixture(t);
  const path = '.github/skills/sample/SKILL.md';
  f.write(path, 'stale');
  for (const surface of ['--docs', '--desktop', '--rust']) {
    const failed = f.result(surface, '--prerequisites-only');
    assert.equal(failed.status, 1, failed.stdout + failed.stderr);
    assert.match(failed.stderr, /content drifted/);
    assert.match(failed.stderr, /Run `node scripts\/sync-repo-skills\.mjs`/);
    assert.equal(readFileSync(join(f.root, path), 'utf8'), 'stale');
  }
  f.syncSkills();
  const recovered = f.result('--docs', '--prerequisites-only');
  assert.equal(recovered.status, 0, recovered.stdout + recovered.stderr);
  assert.equal(f.reached(), false);
  assert.equal(f.pnpmReached(), false);
});

test('close-out still detects skill drift introduced during a docs build', t => {
  const f = fixture(t);
  f.write('bin/pnpm', `#!/bin/sh
if [ "$1" = "--version" ]; then echo 12.18.0; exit 0; fi
echo changed > ../skills/sample/SKILL.md
`);
  const result = f.result('--docs');
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout, /Docs build[\s\S]*Repo skill sync/);
  assert.match(result.stderr, /content drifted/);
  assert.doesNotMatch(result.stdout, /Git diff check/);
});

test('a quiet failing step reports the step name and exit status and stops downstream steps', t => {
  const f = fixture(t);
  f.write('bin/pnpm', '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then printf "12.18.0\\n"; exit 0; fi\nsleep 1\nexit 43\n');
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);

  const res = f.result('--docs');
  assert.equal(res.status, 43, res.stdout + res.stderr);
  const stderrLines = res.stderr.trimEnd().split(/\r?\n/);
  assert.match(res.stdout, /^\[verify\] elapsed: Skill preflight \(\d+s\)$/m);
  assert.match(stderrLines.at(-2), /^\[verify\] elapsed: Docs build \([1-9]\d*s\)$/);
  assert.equal(stderrLines[stderrLines.length - 1], '[verify] failed: Docs build (exit 43)');
  assert.doesNotMatch(res.stdout, /Repo skill sync/);
  assert.match(res.stdout, /repo skills verified/);
});

test('--prerequisites-only diagnoses healthy setup and reaches no build, install, or test step', t => {
  const f = fixture(t);
  const res = f.result('--prerequisites-only');
  assert.equal(res.status, 0, res.stdout + res.stderr);
  assert.match(res.stdout, /Verification prerequisites/);
  assert.match(res.stdout, /IPv4 loopback available/);
  assert.match(res.stdout, /prerequisites passed \(rust,desktop,docs\)/);
  assert.equal(f.reached(), false);
  assert.equal(f.pnpmReached(), false);
  assert.match(res.stdout, /repo skills verified/);
  assert.doesNotMatch(res.stdout, /Rust formatting|Desktop type-check|Docs build|Repo skill sync|all repository checks passed/);
});

test('missing or failing cargo stops verification in prerequisites for Rust', t => {
  const f = fixture(t);
  f.write('bin/cargo', '#!/bin/sh\nexit 127\n');
  chmodSync(join(f.root, 'bin/cargo'), 0o755);

  const res = f.result('--prerequisites-only', '--rust');
  assert.equal(res.status, 1, res.stdout + res.stderr);
  assert.equal(f.reached(), false);
  assert.equal(f.pnpmReached(), false);
  assert.match(res.stderr, /cargo/i);
  assert.match(res.stderr, /rust-toolchain\.toml/);
  assert.doesNotMatch(res.stdout, /Rust formatting/);

  const normalRes = f.result('--rust');
  assert.equal(normalRes.status, 1, normalRes.stdout + normalRes.stderr);
  assert.equal(f.reached(), false);
  assert.doesNotMatch(normalRes.stdout, /Rust formatting/);
});

test('unavailable rustfmt blocks only Rust checks before lock acquisition', t => {
  const f = fixture(t, { CI: '', GITHUB_ACTIONS: '' });
  assert.equal(spawnSync('git', ['init', '-q', f.root]).status, 0);
  f.write('bin/cargo', `#!/bin/sh
case "$*" in
  --version) echo "cargo 1.85.0" ;;
  "fmt --version") echo probed > "$VERIFIER_CARGO_MARKER"; exit 1 ;;
  *) exit 77 ;;
esac
`);

  for (const surface of ['--desktop', '--docs']) {
    const result = f.result('--prerequisites-only', surface);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.equal(f.reached(), false);
  }
  for (const args of [['--rust'], ['--prerequisites-only']]) {
    const result = f.result(...args);
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, /rust-toolchain\.toml/);
    assert.match(result.stderr, /rustup component add rustfmt/);
    assert.match(result.stderr, /cargo fmt --version/);
    assert.doesNotMatch(result.stdout, /Waiting for local verification|Rust formatting/);
    assert.equal(existsSync(join(f.root, '.git/orkworks-verify.lock')), false);
    assert.equal(f.reached(), true);
    rmSync(join(f.root, 'cargo-reached'));
  }
});

test('missing or mismatched pnpm stops verification in prerequisites for Desktop and Docs', t => {
  const f = fixture(t);
  f.write('bin/pnpm', '#!/bin/sh\nexit 127\n');
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);

  const missingPnpm = f.result('--prerequisites-only', '--docs');
  assert.equal(missingPnpm.status, 1, missingPnpm.stdout + missingPnpm.stderr);
  assert.equal(f.pnpmReached(), false);
  assert.match(missingPnpm.stderr, /pnpm/);
  assert.match(missingPnpm.stderr, /12\.18\.0/);

  f.write('bin/pnpm', '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then printf "10.0.0\\n"; exit 0; fi\nprintf reached > "$VERIFIER_PNPM_MARKER"\nexit 0\n');
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);

  const mismatchedPnpm = f.result('--prerequisites-only', '--desktop');
  assert.equal(mismatchedPnpm.status, 1, mismatchedPnpm.stdout + mismatchedPnpm.stderr);
  assert.equal(f.pnpmReached(), false);
  assert.match(mismatchedPnpm.stderr, /12\.18\.0/);
  assert.match(mismatchedPnpm.stderr, /10\.0\.0/);
  assert.match(mismatchedPnpm.stderr, /packageManager/);

  const normalMismatched = f.result('--desktop');
  assert.equal(normalMismatched.status, 1, normalMismatched.stdout + normalMismatched.stderr);
  assert.equal(f.pnpmReached(), false);
  assert.doesNotMatch(normalMismatched.stdout, /Desktop type-check/);
});

test('--prerequisites-only reuses surface selection including --rust, --docs, and --changed', t => {
  const f = fixture(t);
  const git = (...args) => spawnSync('git', ['-C', f.root, ...args], { encoding: 'utf8' });
  assert.equal(git('init', '-q', '-b', 'main').status, 0);
  assert.equal(git('config', 'user.name', 'Test User').status, 0);
  assert.equal(git('config', 'user.email', 'test@example.com').status, 0);
  rmSync(join(f.root, 'apps/desktop'), { recursive: true });
  f.write('bin/cargo', '#!/bin/sh\nexit 127\n');
  chmodSync(join(f.root, 'bin/cargo'), 0o755);
  f.write('docs/guide.md', '# Guide\n');
  assert.equal(git('add', '-A').status, 0);
  assert.equal(git('commit', '-q', '-m', 'init').status, 0);
  assert.equal(git('checkout', '-q', '-b', 'docs-only').status, 0);
  f.write('docs/guide.md', '# Updated\n');
  assert.equal(git('add', 'docs/guide.md').status, 0);
  assert.equal(git('commit', '-q', '-m', 'docs update').status, 0);

  const changedDocs = f.result('--prerequisites-only', '--changed');
  assert.equal(changedDocs.status, 0, changedDocs.stdout + changedDocs.stderr);
  assert.match(changedDocs.stdout, /prerequisites passed \(docs\)/);
  assert.equal(f.reached(), false);
  assert.equal(f.pnpmReached(), false);

  // Separate fixture for --rust with broken pnpm and missing docs.
  const fRust = fixture(t);
  rmSync(join(fRust.root, 'docs'), { recursive: true });
  fRust.write('bin/pnpm', '#!/bin/sh\nexit 127\n');
  const rustOnly = fRust.result('--prerequisites-only', '--rust');
  assert.equal(rustOnly.status, 0, rustOnly.stdout + rustOnly.stderr);
  assert.match(rustOnly.stdout, /prerequisites passed \(rust\)/);
  assert.equal(fRust.reached(), false);
  assert.equal(fRust.pnpmReached(), false);
});

test('--dry-run combined with --prerequisites-only is rejected with usage exit 2', t => {
  const f = fixture(t);
  const res = f.result('--dry-run', '--prerequisites-only');
  assert.equal(res.status, 2, res.stdout + res.stderr);
  assert.match(res.stderr, /--prerequisites-only/);
});

test('pnpm version probes prevent self-switching and preserve existing lockfile edits', t => {
  const f = fixture(t);
  // Simulate standalone pnpm switching to the project pin and recording it on disk.
  f.write('bin/pnpm', `#!/bin/sh
if [ "$1" != --version ]; then exit 78; fi
if [ "$pnpm_config_pm_on_fail" = ignore ]; then
  echo 11.7.0
else
  echo switched >> pnpm-lock.yaml
  echo 12.18.0
fi
`);
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);
  for (const [scope, directory] of [['--docs', 'docs'], ['--desktop', 'apps/desktop']]) {
    const lock = directory + '/pnpm-lock.yaml';
    f.write(lock, '# local edit\n');
    const result = f.result(scope, '--prerequisites-only');
    assert.equal(readFileSync(join(f.root, lock), 'utf8'), '# local edit\n', scope);
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, /pnpm 12\.18\.0 is required.*current pnpm is 11\.7\.0/);
  }
});

test('pnpm version probe runs inside each selected package directory for Corepack compatibility', t => {
  const f = fixture(t);
  // Simulate Corepack: repo root resolves global default 10.0.0, while each package directory resolves its pinned 12.18.0.
  f.write(
    'bin/pnpm',
    '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then\n  case "$PWD" in\n    */apps/desktop|*/docs) printf "12.18.0\\n" ;;\n    *) printf "10.0.0\\n" ;;\n  esac\n  exit 0\nfi\nprintf reached > "$VERIFIER_PNPM_MARKER"\nexit 78\n',
  );
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);

  const ok = f.result('--prerequisites-only');
  assert.equal(ok.status, 0, ok.stdout + ok.stderr);
  assert.match(ok.stdout, /prerequisites passed \(rust,desktop,docs\)/);
  assert.equal(f.pnpmReached(), false);

  // If docs resolves a mismatched version while apps/desktop resolves the pinned version,
  // --desktop passes and --docs fails naming docs/package.json.
  f.write(
    'bin/pnpm',
    '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then\n  case "$PWD" in\n    */apps/desktop) printf "12.18.0\\n" ;;\n    *) printf "10.0.0\\n" ;;\n  esac\n  exit 0\nfi\nprintf reached > "$VERIFIER_PNPM_MARKER"\nexit 78\n',
  );
  chmodSync(join(f.root, 'bin/pnpm'), 0o755);

  const desktopOk = f.result('--prerequisites-only', '--desktop');
  assert.equal(desktopOk.status, 0, desktopOk.stdout + desktopOk.stderr);

  const docsFail = f.result('--prerequisites-only', '--docs');
  assert.equal(docsFail.status, 1, docsFail.stdout + docsFail.stderr);
  assert.match(docsFail.stderr, /docs\/package\.json/);
  assert.match(docsFail.stderr, /10\.0\.0/);
  assert.equal(f.pnpmReached(), false);
});

test('lock failure stops verification without announcing acquisition', {
  skip: process.platform === 'win32',
}, t => {
  const f = fixture(t, { CI: '', GITHUB_ACTIONS: '' });
  assert.equal(spawnSync('git', ['init', '-q', f.root]).status, 0);
  f.write('bin/flock', '#!/bin/sh\nif [ "$1" = "-n" ]; then exit 1; fi\nexit 43\n');
  chmodSync(join(f.root, 'bin/flock'), 0o755);
  const result = f.result('--rust');
  assert.equal(result.status, 43, result.stdout + result.stderr);
  assert.match(result.stdout, /Waiting for local verification in another worktree \(rust\)/);
  assert.doesNotMatch(result.stdout, /Acquired|Rust formatting/);
  assert.equal(f.reached(), false);
});

test('local verification waits for the common Git lock and releases it after failure', {
  skip: process.platform === 'win32',
}, t => {
  const f = fixture(t, { CI: '', GITHUB_ACTIONS: '' });
  rmSync(join(f.root, 'bin/python3'));
  assert.equal(spawnSync('git', ['init', '-q', f.root]).status, 0);
  const immediate = f.result('--rust');
  assert.equal(immediate.status, 77, immediate.stdout + immediate.stderr);
  assert.doesNotMatch(immediate.stdout, /local verification/);
  rmSync(join(f.root, 'cargo-reached'));

  // The expensive child must still see the shell holding the common lock.
  f.write('bin/cargo', `#!/usr/bin/env python3
import fcntl, os, sys
if sys.argv[1] == "--version":
    print("cargo 1.85.0")
    sys.exit(0)
if sys.argv[1:] == ["fmt", "--version"]:
    print("rustfmt 1.8.0")
    sys.exit(0)
with open(".git/orkworks-verify.lock", "a") as lock:
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        open(os.environ["VERIFIER_CARGO_MARKER"], "w").close()
        sys.exit(77)
    raise AssertionError("lock released before Cargo")
`);
  // Shorten the heartbeat only in this disposable checkout.
  const script = readFileSync(join(f.root, 'scripts/verify-repo.sh'), 'utf8');
  f.write('scripts/verify-repo.sh', script.replace('60_000', '1_000'));
  const probe = spawnSync('python3', ['-c', String.raw`
import fcntl, os, re, subprocess
with open(".git/orkworks-verify.lock", "a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    p = subprocess.Popen(["bash", "scripts/verify-repo.sh", "--rust", "--docs"], stdout=subprocess.PIPE, text=True)
    for line in p.stdout:
        if "Waiting for local verification" in line:
            assert "(rust,docs)" in line, line
            break
    else:
        raise AssertionError("no lock contention reported")
    progress = p.stdout.readline()
    elapsed = re.search(r"Still waiting for local verification .*[(]rust,docs[)] after ([0-9]+)s", progress)
    assert elapsed and int(elapsed[1]) >= 1, progress
    assert not os.path.exists("cargo-reached")
    fcntl.flock(lock, fcntl.LOCK_UN)
    output = p.communicate(timeout=20)[0]
    acquired = re.search(r"Acquired local verification lock [(]rust,docs[)] after ([0-9]+)s", output)
    assert acquired and int(acquired[1]) >= int(elapsed[1]), output
    assert acquired.end() < output.index("Rust formatting"), output
    assert p.returncode == 77
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
`], { cwd: f.root, timeout: 45000, encoding: 'utf8', env: {
    ...process.env, CI: '', GITHUB_ACTIONS: '',
    PATH: [join(f.root, 'bin'), process.env.PATH].join(delimiter),
    VERIFIER_CARGO_MARKER: join(f.root, 'cargo-reached'),
  } });
  assert.equal(probe.status, 0, probe.stdout + probe.stderr);
  assert.ok(f.reached());
});

test('failing OpenCode reporter test stops --rust before Cargo compilation and runs once when passing', t => {
  const f = fixture(t);
  const reporterCount = join(f.root, 'reporter-runs');
  f.write(
    'bin/cargo',
    `#!/bin/sh
case "$*" in
  --version) echo "cargo 1.85.0" ;;
  "fmt --version") echo "rustfmt 1.8.0" ;;
  fmt*) exit 0 ;;
  *) printf reached > "$VERIFIER_CARGO_MARKER"; exit 77 ;;
esac
`,
  );
  chmodSync(join(f.root, 'bin/cargo'), 0o755);
  f.write('scripts/check-ollama-route-policy.sh', '#!/bin/sh\nexit 0\n');
  chmodSync(join(f.root, 'scripts/check-ollama-route-policy.sh'), 0o755);
  f.write('scripts/test-rust.sh', '#!/bin/sh\nprintf reached > "$VERIFIER_CARGO_MARKER"\nexit 76\n');
  chmodSync(join(f.root, 'scripts/test-rust.sh'), 0o755);

  // Failing integrity pin must abort before Cargo compilation or Rust tests.
  f.write(
    'crates/orkworksd/scripts/opencode-session-reporter.test.mjs',
    `import assert from 'node:assert/strict';
import { appendFileSync } from 'node:fs';
import test from 'node:test';
test('simulated stale pin failure', () => {
  appendFileSync(${JSON.stringify(reporterCount)}, 'run\\n');
  assert.fail('stale session-metadata.py integrity pin');
});
`,
  );
  const failed = f.result('--rust');
  assert.notEqual(failed.status, 0, failed.stdout + failed.stderr);
  assert.equal(f.reached(), false, failed.stdout + failed.stderr);
  assert.match(failed.stdout, /OpenCode reporter tests/);
  assert.match(failed.stderr, /failed: OpenCode reporter tests/);
  assert.doesNotMatch(failed.stdout, /Rust build|Rust tests/);
  assert.equal(readFileSync(reporterCount, 'utf8').trim().split('\n').length, 1);

  // Passing reporter suite runs exactly once and proceeds to Cargo compilation.
  rmSync(reporterCount);
  f.write(
    'crates/orkworksd/scripts/opencode-session-reporter.test.mjs',
    `import { appendFileSync } from 'node:fs';
import test from 'node:test';
test('passing reporter suite', () => {
  appendFileSync(${JSON.stringify(reporterCount)}, 'run\\n');
});
`,
  );
  const passed = f.result('--rust');
  assert.equal(passed.status, 77, passed.stdout + passed.stderr);
  assert.equal(f.reached(), true, passed.stdout + passed.stderr);
  assert.match(passed.stdout, /OpenCode reporter tests[\s\S]*Rust build/);
  assert.equal(readFileSync(reporterCount, 'utf8').trim().split('\n').length, 1);
});

test('PR and Main CI run reporter tests once after Node setup and before Cargo compilation', () => {
  const opencodeCmd = 'node --test crates/orkworksd/scripts/opencode-session-reporter.test.mjs';
  const posixCmd = 'bash crates/orkworksd/scripts/report-harness-event.test.sh';

  const prCi = readFileSync(join(scripts, '../.github/workflows/pr-ci.yml'), 'utf8').replaceAll('\r\n', '\n');
  const prRustMatch = prCi.match(/^  rust:\n([\s\S]*?)\n  scanner:\n/m);
  assert.ok(prRustMatch, 'expected rust job block in pr-ci.yml');
  const prRust = prRustMatch[1];

  for (const [label, cmd] of [
    ['Test OpenCode session reporter', opencodeCmd],
    ['Test POSIX harness reporter diagnostics', posixCmd],
  ]) {
    assert.equal(prRust.split(cmd).length - 1, 1, `expected single invocation of ${cmd} in pr-ci.yml rust job`);
    const expectedStep =
      `      - name: ${label}\n` +
      `        if: matrix.group == 'runtime'\n` +
      `        run: ${cmd}`;
    assert.ok(prRust.includes(expectedStep), `expected runtime-gated step for ${label} in pr-ci.yml`);
  }

  const prNode = prRust.search(/uses: actions\/setup-node@v\d+/);
  const prToolchain = prRust.indexOf('bash scripts/toolchain-versions.sh');
  const prOpencode = prRust.indexOf(opencodeCmd);
  const prPosix = prRust.indexOf(posixCmd);
  const prRustCache = prRust.indexOf('uses: Swatinem/rust-cache@v2');
  const prSqliteCompile = prRust.indexOf('cargo check --locked --features sqlite-activation');
  const prRustTests = prRust.indexOf('bash scripts/test-rust.sh');
  assert.ok(prNode > -1 && prToolchain > prNode, 'expected Node setup before toolchain record in pr-ci.yml');
  assert.ok(prOpencode > prToolchain, 'expected OpenCode reporter test after Node/toolchain setup in pr-ci.yml');
  assert.ok(prPosix > prOpencode, 'expected POSIX reporter test after OpenCode reporter test in pr-ci.yml');
  assert.ok(prRustCache > prPosix, 'expected reporter tests before rust-cache in pr-ci.yml');
  assert.ok(prSqliteCompile > prPosix && prRustTests > prPosix, 'expected reporter tests before Cargo work in pr-ci.yml');

  const prGateMatch = prCi.match(/^  rust-gate:\n([\s\S]*?)\n  windows-inference:\n/m);
  assert.ok(prGateMatch, 'expected rust-gate job in pr-ci.yml');
  assert.match(prGateMatch[1], /^    needs: \[changes, rust, scanner\]$/m);
  assert.match(prGateMatch[1], /test "\$\{\{ needs\.rust\.result \}\}" = success/);

  const mainCi = readFileSync(join(scripts, '../.github/workflows/main-ci.yml'), 'utf8').replaceAll('\r\n', '\n');
  const mainRustMatch = mainCi.match(/^  rust:\n([\s\S]*)$/m);
  assert.ok(mainRustMatch, 'expected rust job block in main-ci.yml');
  const mainRust = mainRustMatch[1];

  for (const cmd of [opencodeCmd, posixCmd]) {
    assert.equal(mainRust.split(cmd).length - 1, 1, `expected single invocation of ${cmd} in main-ci.yml rust job`);
  }

  const mainNode = mainRust.search(/uses: actions\/setup-node@v\d+/);
  const mainToolchain = mainRust.indexOf('bash scripts/toolchain-versions.sh');
  const mainOpencode = mainRust.indexOf(opencodeCmd);
  const mainPosix = mainRust.indexOf(posixCmd);
  const mainRustCache = mainRust.indexOf('uses: Swatinem/rust-cache@v2');
  const mainRustTests = mainRust.indexOf('bash scripts/test-rust.sh');
  assert.ok(mainNode > -1 && mainToolchain > mainNode, 'expected Node setup before toolchain record in main-ci.yml');
  assert.ok(mainOpencode > mainToolchain, 'expected OpenCode reporter test after Node/toolchain setup in main-ci.yml');
  assert.ok(mainPosix > mainOpencode, 'expected POSIX reporter test after OpenCode reporter test in main-ci.yml');
  assert.ok(mainRustCache > mainPosix && mainRustTests > mainPosix, 'expected reporter tests before Cargo work in main-ci.yml');
});
