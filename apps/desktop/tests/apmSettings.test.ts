import test, { type TestContext } from "node:test";
import childProcess from "node:child_process";
import { syncBuiltinESMExports } from "node:module";
import assert from "node:assert/strict";
import { mkdtemp, readFile, writeFile, chmod, rm, realpath } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import * as apm from "../electron/skillInstall.ts";
import { normalizeSettings, readSettings, writeSettings } from "../electron/settingsMemory.ts";

const installHelp = "  --target TEXT\n  --only [apm|mcp]\n  --dry-run\n  --global\n  --trust-bin / --no-trust-bin\n";
function executableScript(version: string, help = installHelp, failHelp = false) {
  return `#!/bin/sh
case "$*" in
  --version) printf '%s\\n' 'Agent Package Manager (APM) CLI version ${version} (fixture)' ;;
  'install --help') ${failHelp ? 'exit 2' : `printf '%s' '${help}'`} ;;
  *) exit 2 ;;
esac
`;
}

const windows = process.platform === "win32";
const executableName = (name: string) => windows ? `${name}.exe` : name;

function executableFixture(t: TestContext) {
  const replies = new Map<string, { version: string; help: string; failHelp: boolean }>();
  // Windows discovers .exe files, not POSIX scripts. Stub only the subprocess
  // response on Windows; keep real execFile/shebang coverage elsewhere.
  if (windows) {
    const stub = t.mock.method(childProcess, "execFile", (file: string, args: string[], _options: unknown, callback: (error: Error | null, stdout: string, stderr: string) => void) => {
      const reply = replies.get(file);
      assert.ok(reply, "only an owned test fixture may be probed");
      if (args.join(" ") === "--version") callback(null, `Agent Package Manager (APM) CLI version ${reply.version} (fixture)`, "");
      else if (args.join(" ") === "install --help") callback(reply.failHelp ? new Error("fixture help failure") : null, reply.help, "");
      else assert.fail(`unexpected fixture command: ${args.join(" ")}`);
    });
    syncBuiltinESMExports();
    t.after(() => { stub.mock.restore(); syncBuiltinESMExports(); });
  }
  return async (file: string, version: string, help = installHelp, failHelp = false) => {
    replies.set(file, { version, help, failHelp });
    await writeFile(file, windows ? "synthetic selection fixture; never executed" : executableScript(version, help, failHelp));
    if (!windows) await chmod(file, 0o755);
  };
}

function assertPlatformCompatibility(status: Awaited<ReturnType<typeof apm.inspectApm>>) {
  assert.equal(status.available, true);
  assert.equal(status.compatible, !windows);
  if (windows) assert.match(status.message, /Windows APM installation is not yet qualified/);
}

test("explicit APM selection wins over PATH and an invalid selection never falls back", async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "apm-selection-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const fixture = executableFixture(t);
  const automatic = join(root, executableName("apm"));
  const custom = join(root, executableName("custom apm"));
  await fixture(automatic, "0.35.0");
  await fixture(custom, "0.35.0");
  const env = { PATH: root };
  assert.equal(await apm.findApm(env, custom), custom);
  await assert.rejects(apm.findApm(env, join(root, "missing")));
  await assert.rejects(apm.findApm(env, root));
  await assert.rejects(apm.findApm(env, "relative/apm"));
  assert.equal(await apm.findApm(env, null), automatic);
  const status = await apm.inspectApm(env, custom);
  assert.equal(status.path, custom);
  assert.equal(status.version, "0.35.0");
  assertPlatformCompatibility(status);
  await fixture(custom, "0.35.0", installHelp.replace("  --global\n", ""));
  assert.equal((await apm.inspectApm(env, custom)).compatible, false);
  const missing = await apm.inspectApm(env, join(root, "missing"));
  assert.equal(missing.available, false);
  assert.equal(missing.executableOverride, join(root, "missing"));
});

test("APM settings default to automatic detection and persist without replacing other settings", async t => {
  const root = await mkdtemp(join(tmpdir(), "apm-settings-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  assert.equal(normalizeSettings({}).apmExecutablePath, null);
  assert.equal(normalizeSettings({ apmExecutablePath: 123 }).apmExecutablePath, null);
  assert.equal(normalizeSettings({ apmExecutablePath: "relative" }).apmExecutablePath, null);
  const settings = normalizeSettings({ apmExecutablePath: "/custom/apm", untouched: "retained" });
  writeSettings(root, settings);
  assert.equal(readSettings(root).apmExecutablePath, "/custom/apm");
  assert.equal(readSettings(root).untouched, "retained");
});

test("APM admission follows capabilities across versions and reports missing options", async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "apm-capabilities-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const fixture = executableFixture(t);
  const file = join(root, executableName("apm"));
  await fixture(file, "99.0.0");
  const complete = await apm.inspectApm({ PATH: root }, file);
  assert.equal(complete.version, "99.0.0");
  assertPlatformCompatibility(complete);
  for (const flag of ["--target", "--only", "--dry-run", "--global", "--no-trust-bin"]) {
    await fixture(file, "0.33.0", installHelp.replace(flag, flag + "-other"));
    const status = await apm.inspectApm({ PATH: root }, file);
    assert.equal(status.version, "0.33.0");
    assert.equal(status.compatible, false, flag);
    if (windows) assert.match(status.message, /Windows APM installation is not yet qualified/);
    else assert.ok(status.message.includes(flag), status.message);
  }
  await fixture(file, "0.35.0", installHelp, true);
  const failed = await apm.inspectApm({ PATH: root }, file);
  assert.equal(failed.compatible, false);
  assert.match(failed.message, /capabilit.*could not be checked/i);
});

test("APM probe keys follow platform casing and exclude other variables", () => {
  const input = {
    PATH: "/bin", HOME: "/home", TMPDIR: "/tmp", TMP: "tmp", TEMP: "temp",
    LANG: "C", LC_ALL: "C", LC_CTYPE: "C", GH_TOKEN: "marker", PATH_EXTRA: "marker",
    systemROOT: "root", ComSpec: "shell", OrkWorks_API_TOKEN: "marker",
  };
  assert.deepEqual(apm.apmProbeEnvironment(input, false), {
    PATH: "/bin", HOME: "/home", TMPDIR: "/tmp", TMP: "tmp", TEMP: "temp",
    LANG: "C", LC_ALL: "C", LC_CTYPE: "C",
  });
  assert.deepEqual(apm.apmProbeEnvironment({
    Path: "bin", systemROOT: "root", ComSpec: "shell", USERPROFILE: "profile",
    GH_TOKEN: "marker", PathExtExtra: "marker", "WINDıR": "marker",
  }, true), { Path: "bin", systemROOT: "root", ComSpec: "shell", USERPROFILE: "profile" });
});

test("automatic and saved APM checks limit both children and never retry with credentials", { skip: windows }, async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "apm-env-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const file = join(root, "apm");
  const env = {
    PATH: root, HOME: root, LC_ALL: "C", GH_TOKEN: "marker", GITHUB_TOKEN: "marker",
    HTTPS_PROXY: "marker", NODE_OPTIONS: "marker", EXAMPLE_SECRET: "marker",
    OrkWorks_API_TOKEN: "marker", ORKWORKS_API_TOKEN: "marker", APM_POLICY_DISABLE: "1",
  };
  const guard = [
    'echo "$*" >> "$0.calls"',
    '[ "$HOME/apm" = "$0" ] && [ "$PATH" = "$HOME" ] && [ "$LC_ALL" = C ] || exit 1',
    '[ -z "$GH_TOKEN$GITHUB_TOKEN$HTTPS_PROXY$NODE_OPTIONS$EXAMPLE_SECRET$OrkWorks_API_TOKEN$ORKWORKS_API_TOKEN$APM_POLICY_DISABLE" ] || exit 1',
  ].join("\n");
  for (const override of [null, file]) {
    for (const fail of [false, true]) {
      await writeFile(file, executableScript("0.35.0", installHelp, fail).replace("case ", guard + "\ncase "), { mode: 0o755 });
      await writeFile(file + ".calls", "");
      const status = await apm.inspectApm(env, override);
      assert.equal(status.compatible, !fail);
      assert.equal(await readFile(file + ".calls", "utf8"), "--version\ninstall --help\n");
    }
  }
});
