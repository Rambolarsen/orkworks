import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

import { createReleaseBuildPlan, electronBuilderInvocation, sidecarFeatures } from "./packageReleaseConfig.mjs";
import { assertPersonalWindowsVersion } from "./personalWindowsBuild.mjs";
import { assertUnsignedAlphaVersion } from "./unsignedAlpha.mjs";
import { verifyWindowsSidecar } from "./windowsSidecar.mjs";

const appRoot = resolve(import.meta.dirname, "..");
const repoRoot = resolve(appRoot, "..", "..");
const sidecarManifestPath = resolve(repoRoot, "crates", "orkworksd", "Cargo.toml");
const sidecarTargetRoot = resolve(repoRoot, "crates", "orkworksd", "target");
const electronBuilderCliPath = resolve(appRoot, "node_modules", "electron-builder", "cli.js");

function run(command, args, cwd = appRoot) {
  execFileSync(command, args, { cwd, stdio: "inherit" });
}

function stageSidecarBinary(step) {
  const source = resolve(sidecarTargetRoot, step.rustTarget, "release", step.sidecarBinaryName);
  const destination = resolve(sidecarTargetRoot, "release", step.sidecarBinaryName);
  if (step.builderTarget === "win") verifyWindowsSidecar(source);
  mkdirSync(dirname(destination), { recursive: true });
  copyFileSync(source, destination);
}

const channel = process.env.ORKWORKS_RELEASE_CHANNEL ?? "latest";
const { version } = JSON.parse(readFileSync(resolve(appRoot, "package.json"), "utf8"));
if (channel === "unsigned-alpha") assertUnsignedAlphaVersion(version);
if (channel === "personal-windows") assertPersonalWindowsVersion(version);

for (const step of createReleaseBuildPlan(process.platform, process.arch)) {
  const cargoArgs = ["build", "--release", "--manifest-path", sidecarManifestPath, "--target", step.rustTarget];
  const features = sidecarFeatures(step, channel);
  if (features.length > 0) cargoArgs.push("--features", features.join(","));
  if (step.builderTarget === "mac") cargoArgs.push("--locked");
  if (step.builderTarget === "win") {
    cargoArgs.push("--locked", "--config", "target.x86_64-pc-windows-msvc.rustflags=['-C', 'target-feature=+crt-static']");
  }
  run("cargo", cargoArgs, repoRoot);
  stageSidecarBinary(step);
  if (process.argv[2] === "--sidecar-only") continue;
  const { command, args } = electronBuilderInvocation(process.execPath, electronBuilderCliPath, step, {
    channel,
    buildVersion: process.env.ORKWORKS_BUILD_VERSION,
    macBundleVersion: process.env.ORKWORKS_MAC_BUNDLE_VERSION,
  });
  run(command, args);
}
