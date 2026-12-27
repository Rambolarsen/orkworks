import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import { load as yamlLoad } from "js-yaml";

import { channelForVersion } from "../electron/updateService.ts";
import {
  createReleaseBuildPlan, electronBuilderInvocation, sidecarFeatures,
} from "../scripts/packageReleaseConfig.mjs";
import { assertPersonalWindowsVersion, PERSONAL_WINDOWS_VERSION } from "../scripts/personalWindowsBuild.mjs";
import { UNSIGNED_ALPHA_VERSION } from "../scripts/unsignedAlpha.mjs";

test("only the personal Windows build can store sessions in SQLite", () => {
  const features = (platform, arch, channel) => sidecarFeatures(createReleaseBuildPlan(platform, arch)[0], channel);
  for (const channel of ["latest", "nightly", "unsigned-alpha"]) {
    assert.deepEqual(features("win32", "x64", channel), []);
    assert.deepEqual(features("darwin", "arm64", channel), ["vendored-git"]);
  }
  assert.deepEqual(features("win32", "x64", "personal-windows"), ["sqlite-activation"]);
});

test("the personal build has its own version, which never updates", () => {
  assert.equal(channelForVersion(PERSONAL_WINDOWS_VERSION), null);
  assert.doesNotThrow(() => assertPersonalWindowsVersion(PERSONAL_WINDOWS_VERSION));
  for (const version of ["0.3.0", UNSIGNED_ALPHA_VERSION]) {
    assert.throws(() => assertPersonalWindowsVersion(version), /personal build must be/);
  }
});

test("the personal build packages Windows only, without signing", () => {
  const args = (builderTarget) => electronBuilderInvocation(
    "node", "cli.js", { builderTarget, electronArch: "x64" }, { channel: "personal-windows" },
  ).args;
  assert.deepEqual(args("win"), [
    "cli.js", "--win", "--x64", "--publish", "never", "--config", "electron-builder.alpha.yml",
  ]);
  for (const target of ["mac", "linux"]) assert.throws(() => args(target), /only Windows/);
});

test("the workflow keeps the installer out of releases and pull requests", () => {
  const source = readFileSync(
    resolve(import.meta.dirname, "../../../.github/workflows/personal-windows-build.yml"), "utf8");
  const workflow = yamlLoad(source);
  assert.deepEqual(workflow.permissions, { contents: "read" });
  assert.doesNotMatch(source, /secrets\.|environment:|gh release/);
  const steps = workflow.jobs.build.steps;
  const upload = steps.at(-1);
  assert.match(upload.uses, /^actions\/upload-artifact@/);
  assert.equal(upload.if, "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main'");
  assert.equal(steps.filter((step) => step.uses?.startsWith("actions/upload-artifact@")).length, 1);
  assert.equal(upload.with["retention-days"], 3);
});
