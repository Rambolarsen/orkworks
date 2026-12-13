import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { prepareSidecarProfileRoot, resolvePackagedAppLayout } from "./qualifyPackagedPrivacyRecovery.mjs";

assert.equal(process.platform, "win32");
assert.equal(process.arch, "x64");
assert.equal(process.env.GITHUB_ACTIONS, "true", "requires the disposable hosted Windows profile");
const [appDir, qualificationSidecar, output] = process.argv.slice(2);
assert.ok(appDir && qualificationSidecar && output, "expected unpacked app, qualification sidecar, and receipt path");

const layout = resolvePackagedAppLayout("win32", resolve(appDir));
const qualificationPath = join(resolve(appDir), "resources", "orkworksd-brain-qualification.exe");
const root = fs.mkdtempSync(join(tmpdir(), "orkworks-brain-lifecycle-"));
const profile = prepareSidecarProfileRoot({ platform: "win32", tempRoot: root });
fs.copyFileSync(resolve(qualificationSidecar), qualificationPath, fs.constants.COPYFILE_EXCL);
let settled = false;
try {
  const stdout = execFileSync(layout.appBinary, [
    fileURLToPath(new URL("./qualifyPackagedBrainLifecycleDriver.cjs", import.meta.url)),
    layout.asarPath, layout.sidecarBinary, qualificationPath, root,
  ], {
    env: { ...process.env, ELECTRON_RUN_AS_NODE: "1" },
    encoding: "utf8",
    timeout: 65_000,
    windowsHide: true,
  });
  const receipt = JSON.parse(stdout);
  assert.equal(receipt.status, "passed");
  assert.ok(receipt.electron);
  settled = true;
  fs.writeFileSync(resolve(output), JSON.stringify({ ...receipt, buildId: process.env.GITHUB_SHA }, null, 2) + "\n");
  process.stdout.write(stdout);
} finally {
  // On a failed or terminated driver, the hosted runner owns teardown of
  // the disposable profile. Do not remove it while ownership is uncertain.
  if (settled) {
    fs.rmSync(qualificationPath, { force: true });
    fs.rmSync(root, { recursive: true, force: true });
    if (profile.cleanupOrkworksDir) {
      fs.rmSync(profile.orkworksDir, { recursive: true, force: true });
    }
  }
}
