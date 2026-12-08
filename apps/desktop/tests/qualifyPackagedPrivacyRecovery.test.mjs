import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  parseCliArgs,
  prepareSidecarProfileRoot,
  resolvePackagedAppLayout,
  verifyAuthorityDocumentContent,
  verifyNativeCustodyPermissions,
} from "../scripts/qualifyPackagedPrivacyRecovery.mjs";

test("resolvePackagedAppLayout resolves macOS and Windows packaged binaries and rejects unsupported platforms", () => {
  const mac = resolvePackagedAppLayout("darwin", "/release/mac-arm64/OrkWorks.app");
  assert.equal(mac.appBinary, "/release/mac-arm64/OrkWorks.app/Contents/MacOS/OrkWorks");
  assert.equal(mac.sidecarBinary, "/release/mac-arm64/OrkWorks.app/Contents/Resources/orkworksd");
  assert.equal(mac.asarPath, "/release/mac-arm64/OrkWorks.app/Contents/Resources/app.asar");

  const win = resolvePackagedAppLayout("win32", "C:\\release\\win-unpacked");
  assert.equal(win.appBinary, join("C:\\release\\win-unpacked", "OrkWorks.exe"));
  assert.equal(win.sidecarBinary, join("C:\\release\\win-unpacked", "resources", "orkworksd.exe"));
  assert.equal(win.asarPath, join("C:\\release\\win-unpacked", "resources", "app.asar"));

  assert.throws(() => resolvePackagedAppLayout("linux", "/release/linux"), /macOS and Windows only/);
});

test("prepareSidecarProfileRoot isolates macOS HOME and guards Windows user profiles", () => {
  const temp = fs.mkdtempSync(join(tmpdir(), "orkworks-qualify-unit-"));
  try {
    const macProfile = prepareSidecarProfileRoot({ platform: "darwin", tempRoot: temp });
    assert.equal(macProfile.homeDir, join(temp, "home"));
    assert.equal(macProfile.orkworksDir, join(temp, "home", ".orkworks"));
    assert.equal(macProfile.extraEnv.HOME, join(temp, "home"));
    assert.equal(macProfile.cleanupOrkworksDir, false);

    // Windows without authorization must refuse.
    const fakeWinHome = join(temp, "win-home");
    fs.mkdirSync(fakeWinHome);
    assert.throws(
      () => prepareSidecarProfileRoot({
        platform: "win32",
        tempRoot: temp,
        userHome: fakeWinHome,
        env: {},
        allowWindowsProfile: false,
      }),
      /--allow-windows-profile/,
    );

    // Windows with CI=true succeeds when .orkworks does not exist.
    const winProfile = prepareSidecarProfileRoot({
      platform: "win32",
      tempRoot: temp,
      userHome: fakeWinHome,
      env: { CI: "true" },
      allowWindowsProfile: false,
    });
    assert.equal(winProfile.orkworksDir, join(fakeWinHome, ".orkworks"));
    assert.equal(winProfile.cleanupOrkworksDir, true);

    // Windows MUST refuse if .orkworks already exists (including dangling symlinks) even in CI.
    fs.mkdirSync(join(fakeWinHome, ".orkworks"));
    assert.throws(
      () => prepareSidecarProfileRoot({
        platform: "win32",
        tempRoot: temp,
        userHome: fakeWinHome,
        env: { CI: "true" },
        allowWindowsProfile: true,
      }),
      /already exists/,
    );
    if (process.platform !== "win32") {
      fs.rmdirSync(join(fakeWinHome, ".orkworks"));
      fs.symlinkSync(join(temp, "does-not-exist"), join(fakeWinHome, ".orkworks"));
      assert.throws(
        () => prepareSidecarProfileRoot({
          platform: "win32",
          tempRoot: temp,
          userHome: fakeWinHome,
          env: { CI: "true" },
          allowWindowsProfile: true,
        }),
        /already exists/,
      );
    }
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
});

test("verifyNativeCustodyPermissions enforces strict Unix modes and Windows single-SID protected DACLs", () => {
  const temp = fs.mkdtempSync(join(tmpdir(), "orkworks-custody-unit-"));
  try {
    const privacyDir = join(temp, "privacy");
    fs.mkdirSync(privacyDir, { mode: 0o700 });
    fs.writeFileSync(join(privacyDir, "authority.json"), JSON.stringify({ version: 1, grants: [] }), { mode: 0o600 });
    fs.writeFileSync(join(privacyDir, ".lock"), "", { mode: 0o600 });

    if (process.platform !== "win32") {
      const macEvidence = verifyNativeCustodyPermissions(privacyDir, { platform: "darwin" });
      assert.equal(macEvidence.privacyDirMode, "0700");
      assert.equal(macEvidence.fileModes["authority.json"], "0600");

      fs.chmodSync(join(privacyDir, "authority.json"), 0o644);
      assert.throws(
        () => verifyNativeCustodyPermissions(privacyDir, { platform: "darwin" }),
        /0600/,
      );
      fs.chmodSync(join(privacyDir, "authority.json"), 0o600);
    }

    // Windows ACL verification with mocked PowerShell output.
    const sid = "S-1-5-21-1000-2000-3000-1001";
    const goodAcl = [
      { path: privacyDir, ownerSid: sid, currentSid: sid, protected: true, rules: [{ sid, rights: "FullControl", type: "Allow", inherited: false }] },
      { path: join(privacyDir, "authority.json"), ownerSid: sid, currentSid: sid, protected: true, rules: [{ sid, rights: "FullControl", type: "Allow", inherited: false }] },
      { path: join(privacyDir, ".lock"), ownerSid: sid, currentSid: sid, protected: true, rules: [{ sid, rights: "FullControl", type: "Allow", inherited: false }] },
    ];
    const winEvidence = verifyNativeCustodyPermissions(privacyDir, {
      platform: "win32",
      execFile: () => JSON.stringify(goodAcl),
    });
    assert.equal(winEvidence.protectedAclCount, 3);
    assert.equal(winEvidence.singleUserSidVerified, true);

    const leakedAcl = structuredClone(goodAcl);
    leakedAcl[1].rules.push({ sid: "S-1-1-0", rights: "Read", type: "Allow", inherited: false });
    assert.throws(
      () => verifyNativeCustodyPermissions(privacyDir, {
        platform: "win32",
        execFile: () => JSON.stringify(leakedAcl),
      }),
      /single-ACE private DACL/,
    );

    const docEvidence = verifyAuthorityDocumentContent(privacyDir, ["secret-token"]);
    assert.equal(docEvidence.version, 1);
    assert.equal(docEvidence.grantCount, 0);
    assert.throws(
      () => verifyAuthorityDocumentContent(privacyDir, ["grants"]),
      /must not contain sensitive marker/,
    );
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
});

test("parseCliArgs parses supported flags and rejects unknown arguments", () => {
  const parsed = parseCliArgs([
    "--app-dir", "/tmp/OrkWorks.app",
    "--build-id", "abc123",
    "--output-json", "/tmp/receipt.json",
    "--allow-windows-profile",
  ]);
  assert.deepEqual(parsed, {
    appDir: "/tmp/OrkWorks.app",
    buildId: "abc123",
    outputJsonPath: "/tmp/receipt.json",
    allowWindowsProfile: true,
  });
  assert.throws(() => parseCliArgs(["--unknown"]), /Unsupported argument/);
});
