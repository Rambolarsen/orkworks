import test from "node:test";
import assert from "node:assert/strict";
import path from "node:path";

import {
  getDevRepoRoot,
  getDevUserDataPath,
  getPackagedSidecarPath,
  LEGACY_USER_DATA_DIR_NAME,
  resolvePreservedUserDataPath,
} from "../electron/paths.ts";

test("resolves the repo root from the compiled Electron directory", () => {
  const root = path.join("/Users/example/workspace/orkworks");
  const compiledElectronDir = path.join(root, "apps", "desktop", "dist-electron");

  assert.equal(getDevRepoRoot(compiledElectronDir), path.resolve(root));
});

test("uses the .exe suffix for packaged Windows sidecars", () => {
  assert.equal(
    getPackagedSidecarPath("C:\\Users\\example\\AppData\\Local\\Programs\\orkwork\\resources", "win32"),
    path.join("C:\\Users\\example\\AppData\\Local\\Programs\\orkwork\\resources", "orkworksd.exe"),
  );
});

test("pins default orkwork and dev userData paths to the legacy OrkWorks directory", () => {
  const appDataPath = path.join("/Users/example/Library/Application Support");
  const legacyPath = path.resolve(path.join(appDataPath, LEGACY_USER_DATA_DIR_NAME));

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: path.join(appDataPath, "orkwork"),
      appName: "orkwork",
      hasUserDataDirSwitch: false,
      packageName: "orkworks-desktop",
    }),
    legacyPath,
  );

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: path.join(appDataPath, "orkworks-desktop"),
      appName: "orkwork",
      hasUserDataDirSwitch: false,
      packageName: "orkworks-desktop",
    }),
    legacyPath,
  );

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: path.join(appDataPath, "Electron"),
      appName: "orkwork",
      hasUserDataDirSwitch: false,
      packageName: "orkworks-desktop",
    }),
    legacyPath,
  );

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: legacyPath,
      appName: "orkwork",
      hasUserDataDirSwitch: false,
      packageName: "orkworks-desktop",
    }),
    null,
  );
});

test("never overrides explicit --user-data-dir or custom test userData paths", () => {
  const appDataPath = path.join("/Users/example/Library/Application Support");

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: path.join(appDataPath, "orkwork"),
      appName: "orkwork",
      hasUserDataDirSwitch: true,
      packageName: "orkworks-desktop",
    }),
    null,
  );

  assert.equal(
    resolvePreservedUserDataPath({
      appDataPath,
      currentUserDataPath: path.join("/tmp/isolated-test-profile"),
      appName: "orkwork",
      hasUserDataDirSwitch: false,
      packageName: "orkworks-desktop",
    }),
    null,
  );
});

test("derives dev-port userData under the preserved legacy OrkWorks base directory", () => {
  const appDataPath = path.join("/Users/example/Library/Application Support");
  const base = resolvePreservedUserDataPath({
    appDataPath,
    currentUserDataPath: path.join(appDataPath, "orkwork"),
    appName: "orkwork",
    hasUserDataDirSwitch: false,
    packageName: "orkworks-desktop",
  });
  assert.ok(base);
  const devPath = getDevUserDataPath("/Users/example/workspace/orkworks/apps/desktop/dist-electron", base, "5273");
  assert.equal(path.dirname(devPath), base);
  assert.match(path.basename(devPath), /^dev-[0-9a-f]{12}$/);
});
