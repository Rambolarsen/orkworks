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
// Keep the original compiled modules intact. The disposable app entry loads
// them from a sibling ASAR and supplies only fixture dependencies.
const original = fs.mkdtempSync(join(layout.resourcesDir, "qualification-original-"));
const entry = join(layout.resourcesDir, "app");
const originalAsar = join(original, "app.asar");
const unpacked = layout.asarPath + ".unpacked";
const originalUnpacked = originalAsar + ".unpacked";
const desktopReceipt = join(root, "electron-lifecycle.json");
const driver = fileURLToPath(new URL("./qualifyPackagedBrainLifecycleDriver.cjs", import.meta.url));
let settled = false;
let ownsEntry = false;
try {
  fs.renameSync(layout.asarPath, originalAsar);
  if (fs.existsSync(unpacked)) fs.renameSync(unpacked, originalUnpacked);
  fs.mkdirSync(entry);
  ownsEntry = true;
  fs.writeFileSync(join(entry, "package.json"), JSON.stringify({ name: "orkworks-lifecycle-witness", main: "main.cjs" }));
  fs.writeFileSync(join(entry, "main.cjs"), "require(" + JSON.stringify(driver) + ");\n");
  const env = {
    ...process.env,
    ORKWORKS_BRAIN_LIFECYCLE_ARGS: JSON.stringify([originalAsar, layout.sidecarBinary, qualificationPath, root, desktopReceipt, profile.orkworksDir]),
  };
  delete env.ELECTRON_RUN_AS_NODE;
  execFileSync(layout.appBinary, [], { env, stdio: "inherit", timeout: 140_000, windowsHide: true });
  const receipt = JSON.parse(fs.readFileSync(desktopReceipt, "utf8"));
  assert.equal(receipt.status, "passed");
  assert.ok(receipt.electron);
  assert.equal(receipt.scenarios.nativeBeforeQuitSettles, true);
  assert.equal(receipt.scenarios.registeredInvocationSettlesPipesAndDescendants, true);
  assert.equal(receipt.scenarios.registeredCancellationRetainsNativeCustody, true);
  assert.equal(receipt.scenarios.registeredQueryFailureBlocksAdoptionAndShutdown, true);
  assert.equal(receipt.scenarios.inheritedCodexDirectManualAndBackgroundSettle, true);
  assert.equal(receipt.scenarios.claudeDirectManualAndBackgroundSettle, true);
  assert.equal(receipt.scenarios.inheritedCodexCmdManualAndBackgroundSettle, true);
  assert.equal(receipt.scenarios.claudeBatManualAndBackgroundSettle, true);
  assert.equal(receipt.scenarios.changedAndShadowedWrappersRefuseLaunch, true);
  assert.equal(receipt.scenarios.registeredSharedOwnerManualAndBackgroundSettle, true);
  assert.equal(receipt.scenarios.registeredSharedOwnerStaleSelectionNeverResumes, true);
  settled = true;
  fs.writeFileSync(resolve(output), JSON.stringify({ ...receipt, buildId: process.env.GITHUB_SHA }, null, 2) + "\n");
  process.stdout.write(JSON.stringify(receipt) + "\n");
} finally {
  if (ownsEntry) fs.rmSync(entry, { recursive: true, force: true });
  if (fs.existsSync(originalAsar)) fs.renameSync(originalAsar, layout.asarPath);
  if (fs.existsSync(originalUnpacked)) fs.renameSync(originalUnpacked, unpacked);
  fs.rmdirSync(original);
  // The runner owns failed-profile teardown while process ownership is uncertain.
  if (settled) {
    fs.rmSync(qualificationPath, { force: true });
    fs.rmSync(root, { recursive: true, force: true });
    if (profile.cleanupOrkworksDir) {
      fs.rmSync(profile.orkworksDir, { recursive: true, force: true });
    }
  }
}
