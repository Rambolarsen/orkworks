import assert from "node:assert/strict";
import childProcess from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { replaceWindowsFile } from "../electron/windowsFileReplacement.ts";

test("replacement supplies only startup settings and operation paths, even on failure", t => {
  const original = process.env;
  const root = "D:\\Windows";
  const system = root + "\\System32";
  const temporary = "D:\\a & $x 'Ø'\\new";
  const target = "D:\\a & $x 'Ø'\\current";
  const failure = new Error("replacement failed");
  const launch = t.mock.method(childProcess, "execFileSync", () => { throw failure; });
  t.after(() => {
    process.env = original;
    launch.mock.restore();
    syncBuiltinESMExports();
  });
  syncBuiltinESMExports();
  process.env = {
    SystemRoot: root, WINDIR: "ignored", TEMP: "D:\\temp", TMP: "D:\\tmp",
    PATH: "D:\\tools", PSModulePath: "modules", GITHUB_TOKEN: "synthetic",
    NODE_OPTIONS: "ignored", OrkWorks_Target: "spoof", ORKWORKS_SESSION_TOKEN: "private",
  };
  for (const kind of ["settings", "knowledge"] as const) {
    assert.throws(() => replaceWindowsFile(temporary, target, kind), failure);
    const [program, args, options] = launch.mock.calls.at(-1)!.arguments;
    assert.equal(program, system + "\\WindowsPowerShell\\v1.0\\powershell.exe");
    assert.deepEqual(args.slice(0, 4), ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]);
    assert.ok(!args.join(" ").includes("Ø"));
    assert.deepEqual({ ...options.env }, {
      SystemRoot: root, WINDIR: root, PATH: system, TEMP: "D:\\temp", TMP: "D:\\tmp",
      ORKWORKS_TEMPORARY: temporary, ORKWORKS_TARGET: target, ORKWORKS_BACKUP: temporary + ".bak",
    });
    assert.equal(options.stdio, "ignore");
    assert.equal(options.timeout, kind === "knowledge" ? 5000 : undefined);
    assert.equal(options.windowsHide, kind === "knowledge" ? true : undefined);
  }
  process.env = {};
  assert.throws(() => replaceWindowsFile(temporary, target, "settings"), /Windows directory/);
  assert.equal(launch.mock.callCount(), 2);
});

test("native Windows replacement publishes and removes the backup, and rejects missing targets",
  { skip: process.platform !== "win32" }, t => {
    const dir = mkdtempSync(join(tmpdir(), "replace Ø & '$x' "));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const target = join(dir, "current");
    const temporary = join(dir, "new");
    writeFileSync(target, "old");
    writeFileSync(temporary, "new");
    replaceWindowsFile(temporary, target, "knowledge");
    assert.equal(readFileSync(target, "utf8"), "new");
    assert.deepEqual(readdirSync(dir), ["current"]);
    writeFileSync(temporary, "retry");
    assert.throws(() => replaceWindowsFile(temporary, join(dir, "missing"), "settings"));
    assert.equal(readFileSync(temporary, "utf8"), "retry");
    assert.equal(readFileSync(target, "utf8"), "new");
  });
