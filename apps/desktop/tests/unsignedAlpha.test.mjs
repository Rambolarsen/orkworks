import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { load as yamlLoad } from "js-yaml";

import { channelForVersion } from "../electron/updateService.ts";
import { parseStableTag } from "../scripts/dailyRelease.mjs";
import { electronBuilderInvocation } from "../scripts/packageReleaseConfig.mjs";
import { stageNightlyVersions } from "../scripts/prepareDailyRelease.mjs";
import {
  assertAlphaAssets,
  assertExceptionOpen,
  assertUnsignedAlphaVersion,
  checkExceptionOpen,
  renderAlphaNotes,
  UNSIGNED_ALPHA_TAG,
  UNSIGNED_ALPHA_VERSION,
  verifyUnsignedAlphaArtifact,
} from "../scripts/unsignedAlpha.mjs";
import { createReleaseArtifactExpectation } from "../scripts/verifyReleaseArtifact.mjs";
import {
  createWindowsInstallerExpectation,
  readAuthenticodeSignature,
  verifyInstalledWindowsApp,
} from "../scripts/windowsInstallerSmokeTest.mjs";

const desktopRoot = resolve(import.meta.dirname, "..");
const repoRoot = resolve(desktopRoot, "..", "..");
const readText = (...parts) => readFileSync(resolve(repoRoot, ...parts), "utf8");
const readYaml = (...parts) => yamlLoad(readText(...parts));
const SHA = "a".repeat(40);

function tempDir(t) {
  const path = mkdtempSync(join(tmpdir(), "orkworks-alpha-"));
  t.after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

test("only the approved version may be unsigned, and it has no update channel", () => {
  assert.doesNotThrow(() => assertUnsignedAlphaVersion(UNSIGNED_ALPHA_VERSION));
  for (const version of ["0.3.0", "0.3.0-alpha.2", "0.3.1", undefined]) {
    assert.throws(() => assertUnsignedAlphaVersion(version), /approved only for/);
  }
  assert.equal(channelForVersion(UNSIGNED_ALPHA_VERSION), null);
});

test("signed release paths reject the alpha identity", () => {
  assert.throws(() => parseStableTag(UNSIGNED_ALPHA_TAG, UNSIGNED_ALPHA_VERSION), /canonical stable tag/);
  assert.throws(
    () => stageNightlyVersions({ packageJson: "{}", cargoToml: "", cargoLock: "", version: UNSIGNED_ALPHA_VERSION }),
    /nightly release version is invalid/,
  );
  assert.throws(
    () => createReleaseArtifactExpectation("darwin", "arm64", UNSIGNED_ALPHA_VERSION, "/r", "unsigned-alpha"),
    /release channel must be/,
  );
  const release = readYaml(".github/workflows/release.yml");
  assert.ok(release.on.push.tags.includes("!v*-alpha.*"));
  assert.doesNotMatch(readText(".github/workflows/release.yml"), /unsigned-?alpha|electron-builder\.alpha/i);
});

test("only the alpha channel selects the unsigned configuration", () => {
  const args = (channel, builderTarget, electronArch) => electronBuilderInvocation(
    "node", "cli.js", { builderTarget, electronArch },
    { channel, buildVersion: "1.2.3.4", macBundleVersion: "1.2.3" },
  ).args;
  assert.deepEqual(args("unsigned-alpha", "mac", "arm64"), [
    "cli.js", "--mac", "dmg", "--arm64", "--publish", "never", "--config", "electron-builder.alpha.yml",
  ]);
  assert.deepEqual(args("unsigned-alpha", "win", "x64"), [
    "cli.js", "--win", "--x64", "--publish", "never", "--config", "electron-builder.alpha.yml",
  ]);
  for (const channel of ["latest", "nightly"]) {
    assert.equal(args(channel, "mac", "arm64").includes("electron-builder.alpha.yml"), false);
  }
  assert.throws(() => args("unsigned-alpha", "linux", "x64"), /only macOS and Windows/);

  const config = readYaml("apps/desktop/electron-builder.alpha.yml");
  assert.equal(config.extends, "./electron-builder.yml");
  assert.equal(config.publish, null);
  assert.equal(config.win.publish, null);
  assert.equal(config.mac.identity, "-");
  assert.equal(config.mac.notarize, false);
  assert.equal(config.nsis.differentialPackage, false);
});

test("the exception closes after an alpha or a signed release", async () => {
  const earlier = [{ tag_name: "v0.1.0", draft: true }, { tag_name: "v0.2.0", draft: false }];
  assert.doesNotThrow(() => assertExceptionOpen({ releases: earlier, alphaTagExists: false }));
  assert.throws(() => assertExceptionOpen({ releases: earlier, alphaTagExists: true }), /exception has ended/);
  for (const release of [
    { tag_name: UNSIGNED_ALPHA_TAG, draft: true },
    { tag_name: "v0.3.1", draft: false },
    { tag_name: "v0.3.0-nightly.20261224.1.1", draft: false },
  ]) {
    assert.throws(() => assertExceptionOpen({ releases: [...earlier, release], alphaTagExists: false }));
  }
  assert.doesNotThrow(() => assertExceptionOpen({
    releases: [...earlier, { tag_name: "v0.3.1", draft: true }], alphaTagExists: false,
  }));

  const fetchWithTagStatus = (status) => async (url) => (url.includes("/git/ref/")
    ? new Response("{}", { status })
    : new Response(JSON.stringify(earlier), { status: 200 }));
  const check = (status) => checkExceptionOpen({ repository: "o/r", token: "t", fetchImpl: fetchWithTagStatus(status) });
  await check(404);
  await assert.rejects(check(200), /already exists/);
  await assert.rejects(check(500), /tag check failed with 500/);
});

test("alpha packages need complete contents and no update files", (t) => {
  for (const [platform, arch] of [["darwin", "arm64"], ["win32", "x64"]]) {
    const releaseDir = tempDir(t);
    const expected = createReleaseArtifactExpectation(platform, arch, UNSIGNED_ALPHA_VERSION, releaseDir);
    const resources = join(expected.scriptsDir, "..");
    const write = (path) => {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, "x");
    };
    for (const path of [
      expected.installerPath, expected.appPath, expected.sidecarPath, ...expected.scriptPaths,
      join(resources, "knowledge", "starter.json"), join(resources, "knowledge", "public-key.pem"),
      join(releaseDir, "builder-debug.yml"),
    ]) write(path);
    const verify = () => verifyUnsignedAlphaArtifact({ platform, arch, version: UNSIGNED_ALPHA_VERSION, releaseDir });

    verify();
    for (const path of [
      join(resources, "app-update.yml"), join(releaseDir, "latest.yml"),
      join(releaseDir, "OrkWorks.zip"), join(releaseDir, "OrkWorks.blockmap"),
    ]) {
      write(path);
      assert.throws(verify, /must not contain update files/);
      rmSync(path);
    }
    rmSync(expected.sidecarPath);
    assert.throws(verify, /Rust sidecar missing/);
  }
});

test("Windows smoke verification requires every alpha file to be unsigned", () => {
  const expectation = createWindowsInstallerExpectation({
    version: UNSIGNED_ALPHA_VERSION, releaseDir: "r", installDir: "i", productName: "OrkWorks", unsignedAlpha: true,
  });
  const present = { statSync: () => ({ isFile: () => true, isDirectory: () => true, size: 1 }) };
  const checked = [];
  verifyInstalledWindowsApp(expectation, present, (path) => {
    checked.push(path);
    return { status: "NotSigned" };
  });
  assert.deepEqual(checked, [expectation.installerPath, expectation.appPath, expectation.sidecarPath]);
  for (const status of ["Valid", "HashMismatch", undefined]) {
    assert.throws(() => verifyInstalledWindowsApp(expectation, present, () => ({ status })), /expected an unsigned/);
  }
  assert.throws(() => createWindowsInstallerExpectation({
    version: "0.3.0", releaseDir: "r", installDir: "i", productName: "OrkWorks", unsignedAlpha: true,
  }), /approved only for/);
});

test("signature checks do not inherit PowerShell 7 modules", (t) => {
  const previous = process.env.PSModulePath;
  process.env.PSModulePath = "powershell-7-modules";
  t.after(() => {
    if (previous === undefined) delete process.env.PSModulePath;
    else process.env.PSModulePath = previous;
  });
  let childEnv;
  const result = readAuthenticodeSignature("app.exe", (_command, _args, options) => {
    childEnv = options.env;
    return '{"status":"NotSigned","publisher":""}';
  });
  assert.equal(result.status, "NotSigned");
  assert.equal(childEnv.ORKWORKS_SIGNATURE_PATH, "app.exe");
  assert.equal(Object.keys(childEnv).some((name) => name.toLowerCase() === "psmodulepath"), false);
});

test("the draft contains exactly two installers and matching checksums", (t) => {
  const dir = tempDir(t);
  const names = [`OrkWorks-${UNSIGNED_ALPHA_VERSION}-mac-arm64.dmg`, `OrkWorks-${UNSIGNED_ALPHA_VERSION}-win-x64.exe`];
  for (const name of names) writeFileSync(join(dir, name), name);
  const line = (name) => `${createHash("sha256").update(name).digest("hex")}  ${name}\n`;
  writeFileSync(join(dir, "SHA256SUMS.txt"), names.map(line).sort().join(""));
  assertAlphaAssets(dir);
  writeFileSync(join(dir, "latest.yml"), "x");
  assert.throws(() => assertAlphaAssets(dir), /asset set is wrong/);
  rmSync(join(dir, "latest.yml"));
  writeFileSync(join(dir, names[0]), "changed");
  assert.throws(() => assertAlphaAssets(dir), /checksums do not match/);
});

test("draft notes name the source and stay marked as unfinished", () => {
  const notes = renderAlphaNotes(readText("apps/desktop/unsigned-alpha-notes.md"), SHA);
  assert.match(notes, new RegExp(`Built from commit ${SHA}`));
  assert.match(notes, /^> \*\*DRAFT\. Do not publish yet\.\*\*/);
  assert.match(notes, /This build is unsigned/);
  assert.throws(() => renderAlphaNotes("{{SOURCE_SHA}}", "main"), /SHA is invalid/);
});

test("alpha workflow is manual, holds no signing secrets and only drafts", () => {
  const source = readText(".github/workflows/unsigned-alpha.yml");
  const workflow = yamlLoad(source);
  const { preflight, validate, build, draft } = workflow.jobs;

  assert.deepEqual(Object.keys(workflow.on), ["workflow_dispatch"]);
  assert.deepEqual(workflow.permissions, { contents: "read" });
  assert.doesNotMatch(source, /secrets\.|environment:|CSC_LINK|APPLE_|WIN_EXPECTED_PUBLISHER/);
  assert.match(preflight.steps[0].if, /github\.ref != 'refs\/heads\/main'/);
  assert.equal(validate.uses, "./.github/workflows/main-ci.yml");
  assert.equal(validate.with.source_sha, "${{ github.sha }}");
  assert.equal(validate.needs, "preflight");
  assert.equal(build.needs, "validate");
  assert.equal(draft.needs, "build");
  for (const job of [preflight, validate, build]) assert.equal(job.permissions, undefined);
  assert.deepEqual(draft.permissions, { contents: "write" });
  for (const job of [preflight, build, draft]) {
    const checkout = job.steps.find((step) => step.uses?.startsWith("actions/checkout@"));
    assert.deepEqual(checkout.with, { ref: "${{ github.sha }}", "persist-credentials": false });
  }

  const steps = build.steps.map((step) => step.name);
  const upload = steps.indexOf("Upload artifacts");
  for (const name of [
    "Verify packaged contents and absence of update files",
    "Verify ad-hoc macOS signatures",
    "Smoke-test unsigned Windows installer",
    "Qualify packaged privacy recovery",
  ]) assert.ok(steps.indexOf(name) >= 0 && steps.indexOf(name) < upload, name);

  assert.equal(build.steps.find((step) => step.name === "Qualify packaged privacy recovery").shell, "bash");

  const names = draft.steps.map((step) => step.name);
  assert.ok(names.indexOf("Recheck that the exception is still open") < names.indexOf("Create draft prerelease"));
  assert.match(draft.steps.at(-1).run, /--draft --prerelease/);
});
