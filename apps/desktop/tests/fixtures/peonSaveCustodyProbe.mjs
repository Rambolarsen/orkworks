// Run outside Electron with the disposable qualification bundle as the sole argument.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import { basename, join } from "node:path";

assert.equal(process.platform, "darwin");
assert.equal(process.argv.length, 3, "Expected the disposable Peon Save Qualification.app path");
const bundle = fs.realpathSync(process.argv[2]);
assert.equal(basename(bundle), "Peon Save Qualification.app");
const contents = join(bundle, "Contents");
const bundleId = execFileSync("/usr/bin/plutil", [
  "-extract", "CFBundleIdentifier", "raw", "-o", "-", join(contents, "Info.plist"),
], { encoding: "utf8" }).trim();
assert.equal(bundleId, "ai.orkworks.qualification.peonsave");
// Use the same pinned ASAR reader as electron-builder, without launching Electron.
const requireBuilder = createRequire(import.meta.resolve("electron-builder/package.json"));
const requireBuilderLib = createRequire(requireBuilder.resolve("app-builder-lib/package.json"));
const { extractFile } = requireBuilderLib("@electron/asar");
const manifest = JSON.parse(extractFile(join(contents, "Resources", "app.asar"), "package.json").toString("utf8"));
assert.equal(manifest.name, "orkworks-peon-save-qualification");
assert.equal(manifest.productName, "Peon Save Qualification");
assert.equal(manifest.main, "dist-electron/peonSaveQualification.cjs");
const executable = join(contents, "MacOS", "Peon Save Qualification");

// Use the ASCII part of the synthetic row so JSON escaping does not hide it.
const markers = ["synthetic native Save", "4274afff-869d-4893-8d44-d37fd6277375"];
const needles = markers.flatMap(marker => [Buffer.from(marker), Buffer.from(marker, "utf16le")]);

function assertNoMarker(bytes, surface) {
  assert(!needles.some(needle => bytes.includes(needle)), `Synthetic marker found in ${surface}`);
}

function scanFixtureFiles(directory) {
  let files = 0;
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    assertNoMarker(Buffer.from(entry.name), "fixture entry name");
    if (entry.isDirectory()) {
      files += scanFixtureFiles(path);
    } else if (entry.isFile()) {
      assertNoMarker(fs.readFileSync(path), path);
      files++;
    }
  }
  return files;
}

const root = fs.mkdtempSync("/private/tmp/orkworks-native-save.");
const runs = join(root, "runs");
const profile = join(runs, "profile");
fs.mkdirSync(runs, { mode: 0o700 });

function runCase(scenario, expected) {
  const child = spawnSync(executable, [`--user-data-dir=${profile}`, "--enable-logging=stderr"], {
    cwd: runs,
    env: { ORKWORKS_PEON_SAVE_ROOT: runs, ORKWORKS_PEON_SAVE_CASE: scenario },
    timeout: 130_000,
    killSignal: "SIGKILL",
  });
  assert.ifError(child.error);
  assert.equal(child.status, 0, `${scenario} failed (signal ${child.signal ?? "none"})`);
  assertNoMarker(child.stdout, `${scenario} stdout`);
  assertNoMarker(child.stderr, `${scenario} stderr`);
  const files = scanFixtureFiles(runs);
  const profileFiles = scanFixtureFiles(profile);
  assert(profileFiles > 0, "Expected real Electron profile files");
  const receipts = fs.readFileSync(join(runs, scenario, "receipt.ndjson"), "utf8")
    .trim().split("\n").map(line => JSON.parse(line));
  assert.equal(receipts.filter(receipt => receipt.event === "assertion-failed").length, 0);
  assert.deepEqual(receipts.filter(receipt => receipt.event === "verified"), [{
    event: "verified", result: expected, previewAvailable: false, consumed: 0, commits: 0, selectionsChecked: 1,
  }]);
  return { files, profileFiles };
}

try {
  const discarded = runCase("custody", "discarded");
  const restarted = runCase("custody-restart", "restart");
  console.log(JSON.stringify({ discarded, restarted }));
  fs.rmSync(root, { recursive: true });
} catch (error) {
  console.error(`Custody fixture directory retained at ${root}`);
  throw error;
}
