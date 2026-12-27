// Support for the owner's own unsigned Windows build with SQLite session storage
// (ADR 0159, amendment of 2026-12-27). It is never released.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { stageReleaseVersionFiles } from "./prepareDailyRelease.mjs";
import { verifyArtifactWithoutUpdates } from "./unsignedAlpha.mjs";

// The suffix belongs to no update channel. An update would install a build that
// cannot open a workspace moved to SQLite.
export const PERSONAL_WINDOWS_VERSION = "0.3.0-sqlite.1";

export function assertPersonalWindowsVersion(version) {
  if (version !== PERSONAL_WINDOWS_VERSION) {
    throw new Error(`the personal build must be ${PERSONAL_WINDOWS_VERSION}, got ${version}`);
  }
}

function runCli([command]) {
  const appRoot = resolve(import.meta.dirname, "..");
  if (command === "--stage") {
    stageReleaseVersionFiles({ repoRoot: resolve(appRoot, "..", ".."), version: PERSONAL_WINDOWS_VERSION });
  } else if (command === "--verify") {
    const { version } = JSON.parse(readFileSync(join(appRoot, "package.json"), "utf8"));
    assertPersonalWindowsVersion(version);
    verifyArtifactWithoutUpdates({
      platform: process.platform, arch: process.arch, version, releaseDir: join(appRoot, "release"),
    });
  } else {
    throw new Error("unsupported personal build command");
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  runCli(process.argv.slice(2));
}
