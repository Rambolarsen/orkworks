const { spawnSync } = require('node:child_process');
const { accessSync, constants, existsSync, readFileSync, statSync } = require('node:fs');
const { createRequire } = require('node:module');
const { delimiter, join, resolve } = require('node:path');

const root = resolve(__dirname, '..');
const fail = message => {
  console.error(`[verify] ${message}`);
  process.exit(1);
};

function parseArgs(argv) {
  let raw = 'rust,desktop,docs';
  const pnpmVersions = new Map();
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--surfaces') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) {
        fail('Expected a comma-separated surface list after --surfaces.');
      }
      raw = value;
      i += 1;
    } else if (argv[i] === '--desktop-pnpm-version') {
      if (i + 1 >= argv.length) {
        fail('Expected a version value after --desktop-pnpm-version.');
      }
      pnpmVersions.set('apps/desktop', argv[i + 1].trim());
      i += 1;
    } else if (argv[i] === '--docs-pnpm-version') {
      if (i + 1 >= argv.length) {
        fail('Expected a version value after --docs-pnpm-version.');
      }
      pnpmVersions.set('docs', argv[i + 1].trim());
      i += 1;
    } else {
      fail(`Unexpected argument: ${argv[i]}`);
    }
  }
  const allowed = new Set(['rust', 'desktop', 'docs']);
  const surfaces = new Set(raw.split(',').map(part => part.trim()).filter(Boolean));
  if (surfaces.size === 0) fail('Expected at least one verification surface.');
  for (const surface of surfaces) {
    if (!allowed.has(surface)) fail(`Unknown verification surface: ${surface}`);
  }
  return { surfaces, pnpmVersions };
}

const { surfaces, pnpmVersions } = parseArgs(process.argv.slice(2));

const expected = readFileSync(join(root, '.nvmrc'), 'utf8').trim();
if (!/^\d+$/.test(expected)) fail('Expected a Node major version in .nvmrc.');
if (process.versions.node.split('.')[0] !== expected) {
  fail(`Node ${expected} is required by .nvmrc; current Node is ${process.versions.node}. Select the pinned Node version before verification.`);
}

const needDesktop = surfaces.has('desktop') || surfaces.has('rust');
const needDocs = surfaces.has('docs');
const pnpmDirs = [];
if (surfaces.has('desktop') && pnpmVersions.has('apps/desktop')) pnpmDirs.push('apps/desktop');
if (surfaces.has('docs') && pnpmVersions.has('docs')) pnpmDirs.push('docs');

for (const surface of pnpmDirs) {
  const pnpmVersion = pnpmVersions.get(surface);
  const manifest = JSON.parse(readFileSync(join(root, surface, 'package.json'), 'utf8'));
  const match = typeof manifest.packageManager === 'string'
    ? manifest.packageManager.trim().match(/^pnpm@([^+\s]+)(?:\+[^\s]+)?$/)
    : null;
  if (!match) {
    fail(`Expected a pnpm@<version> packageManager pin in ${surface}/package.json.`);
  }
  const expectedPnpm = match[1];
  if (!pnpmVersion) {
    fail(`A working pnpm command (${expectedPnpm}, pinned in ${surface}/package.json packageManager) is required on PATH for ${surface} verification.`);
  }
  if (pnpmVersion !== expectedPnpm) {
    fail(`pnpm ${expectedPnpm} is required by ${surface}/package.json (packageManager); current pnpm is ${pnpmVersion}. Activate or install the pinned pnpm version before verification.`);
  }
}

if (surfaces.has('desktop') && process.platform === 'linux' && !process.env.DISPLAY) {
  const available = (process.env.PATH ?? '/usr/bin:/bin').split(delimiter).some(directory => {
    const launcher = join(directory, 'xvfb-run');
    try {
      accessSync(launcher, constants.X_OK);
      return statSync(launcher).isFile();
    } catch {
      return false;
    }
  });
  if (!available) {
    fail('Headless Linux desktop tests require xvfb-run on PATH. Install Xvfb or set DISPLAY to a working X display.');
  }
}

const dependencyDirs = [];
if (needDesktop) dependencyDirs.push('apps/desktop');
if (needDocs) dependencyDirs.push('docs');

for (const surface of dependencyDirs) {
  const directory = join(root, surface);
  const manifest = JSON.parse(readFileSync(join(directory, 'package.json'), 'utf8'));
  const dependencies = { ...manifest.dependencies, ...manifest.devDependencies };
  const missing = Object.keys(dependencies).filter(name =>
    !existsSync(join(directory, 'node_modules', name, 'package.json')));
  if (missing.length) {
    fail(`Missing ${surface} dependencies: ${missing.join(', ')}. Run pnpm --dir ${surface} install --frozen-lockfile with Node from .nvmrc.`);
  }
}

if (needDesktop) {
  try {
    const desktopRequire = createRequire(join(root, 'apps/desktop/package.json'));
    desktopRequire('fs-ext');
  } catch (error) {
    fail(`fs-ext cannot load in host Node ${process.versions.node} (${error.code || 'load error'}). After selecting Node from .nvmrc, run pnpm --dir apps/desktop rebuild fs-ext. No dependencies were rebuilt by this check.`);
  }
}

if (needDocs) {
  const { pythonCommand } = require('../docs/validation/python-command.mjs');
  const probe = spawnSync(pythonCommand, ['-B', '-c', 'import sys; print(sys.version_info[0])'], {
    encoding: 'utf8', timeout: 5000, windowsHide: true,
  });
  if (probe.status !== 0 || probe.stdout.trim() !== '3') {
    fail(`Python 3 is required for docs fixtures. Add ${pythonCommand} to PATH and confirm ${pythonCommand} --version in the same shell.`);
  }
}

// All three suites use IPv4 loopback. Probe once without sending application
// data or relying on a fixed port or an external service.
async function checkLoopback() {
  const net = require('node:net');
  const host = '127.0.0.1';
  const server = net.createServer(socket => socket.destroy());
  const client = new net.Socket();
  let stage = 'bind';
  let timer;
  const deadline = new Promise((_, reject) => {
    timer = setTimeout(() => reject(Object.assign(new Error(), { code: 'ETIMEDOUT' })), 3000);
  });
  try {
    await Promise.race([deadline, new Promise((resolve, reject) => {
      server.once('error', reject);
      server.listen(0, host, resolve);
    })]);
    stage = 'connect';
    await Promise.race([deadline, new Promise((resolve, reject) => {
      client.once('error', reject);
      client.connect(server.address().port, host, resolve);
    })]);
  } catch (error) {
    const denied = ['EPERM', 'EACCES', 'ERR_ACCESS_DENIED'].includes(error.code);
    const reason = denied ? 'denied' : error.code === 'ETIMEDOUT' ? 'timed out' : 'failed';
    throw new Error(`IPv4 loopback ${stage} ${reason} (${error.code || 'socket error'}). ` +
      `Verification requires local sockets. Retry in an authorized environment that permits TCP on ${host}.`);
  } finally {
    clearTimeout(timer);
    client.destroy();
    server.close();
  }
}

checkLoopback().then(
  () => console.log('[verify] IPv4 loopback available (bind and connect).'),
  error => fail(error.message),
);
