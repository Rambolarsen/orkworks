// Support for the single unsigned alpha approved in ADR 0159. Signed stable and
// nightly releases never call this module.
import { createHash } from "node:crypto";
import { appendFileSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { listAllReleases } from "./dailyRelease.mjs";
import { stageReleaseVersionFiles } from "./prepareDailyRelease.mjs";
import { writeChecksumManifest } from "./releaseMetadata.mjs";
import { createReleaseArtifactExpectation, verifyPackagedContents } from "./verifyReleaseArtifact.mjs";

export const UNSIGNED_ALPHA_VERSION = "0.3.0-alpha.1";
export const UNSIGNED_ALPHA_TAG = `v${UNSIGNED_ALPHA_VERSION}`;
const EARLIER_RELEASES = ["v0.1.0", "v0.2.0"];
const CHECKSUMS = "SHA256SUMS.txt";
const INSTALLERS = [
  `OrkWorks-${UNSIGNED_ALPHA_VERSION}-mac-arm64.dmg`,
  `OrkWorks-${UNSIGNED_ALPHA_VERSION}-win-x64.exe`,
];
const UPDATE_FILE = /\.(?:ya?ml|blockmap|zip)$/i;

export function assertUnsignedAlphaVersion(version) {
  if (version !== UNSIGNED_ALPHA_VERSION) {
    throw new Error(`unsigned builds are approved only for ${UNSIGNED_ALPHA_VERSION}, got ${version}`);
  }
}

// `releases` includes drafts only when the token can write releases.
export function assertExceptionOpen({ releases, alphaTagExists }) {
  if (alphaTagExists) throw new Error(`${UNSIGNED_ALPHA_TAG} already exists; the exception has ended`);
  for (const release of releases) {
    if (release.tag_name === UNSIGNED_ALPHA_TAG) {
      throw new Error(`a ${UNSIGNED_ALPHA_TAG} release or draft already exists; the owner must resolve it first`);
    }
    if (release.draft === false && !EARLIER_RELEASES.includes(release.tag_name)) {
      throw new Error(`${release.tag_name} is published; the unsigned alpha exception has ended`);
    }
  }
}

export async function checkExceptionOpen({ repository, token, fetchImpl = fetch }) {
  const releases = await listAllReleases({ repository, token, fetchImpl });
  const response = await fetchImpl(
    `https://api.github.com/repos/${repository}/git/ref/tags/${UNSIGNED_ALPHA_TAG}`,
    { headers: { Accept: "application/vnd.github+json", Authorization: `Bearer ${token}` } },
  );
  if (response.status !== 404 && !response.ok) {
    throw new Error(`GitHub alpha tag check failed with ${response.status}`);
  }
  assertExceptionOpen({ releases, alphaTagExists: response.ok });
}

export function verifyUnsignedAlphaArtifact({ platform, arch, version, releaseDir }) {
  assertUnsignedAlphaVersion(version);
  return verifyArtifactWithoutUpdates({ platform, arch, version, releaseDir });
}

export function verifyArtifactWithoutUpdates({ platform, arch, version, releaseDir }) {
  const expectation = createReleaseArtifactExpectation(platform, arch, version, releaseDir);
  if (!statSync(expectation.installerPath).size) throw new Error("unsigned installer is empty");
  verifyPackagedContents(expectation);
  // electron-builder writes builder-*.yml for debugging; it is never uploaded.
  const updateFiles = readdirSync(releaseDir)
    .filter((name) => UPDATE_FILE.test(name) && !name.startsWith("builder-"));
  if (readdirSync(join(expectation.scriptsDir, "..")).includes("app-update.yml")) {
    updateFiles.push("app-update.yml");
  }
  if (updateFiles.length) {
    throw new Error(`an unsigned build must not contain update files: ${updateFiles.join(", ")}`);
  }
  return expectation;
}

export function assertAlphaAssets(assetDir) {
  const names = readdirSync(assetDir).sort();
  const expected = [...INSTALLERS, CHECKSUMS].sort();
  if (names.join("\n") !== expected.join("\n")) {
    throw new Error(`unsigned alpha asset set is wrong: ${names.join(", ")}`);
  }
  const manifest = INSTALLERS.map((name) => {
    const digest = createHash("sha256").update(readFileSync(join(assetDir, name))).digest("hex");
    return `${digest}  ${name}\n`;
  });
  const recorded = readFileSync(join(assetDir, CHECKSUMS), "utf8").split(/(?<=\n)/).sort();
  if (recorded.join("") !== manifest.sort().join("")) {
    throw new Error("unsigned alpha checksums do not match its installers");
  }
}

export function renderAlphaNotes(template, sourceSha) {
  if (!/^[0-9a-f]{40}$/.test(sourceSha ?? "")) throw new Error("alpha source SHA is invalid");
  if (!template.includes("{{SOURCE_SHA}}")) throw new Error("alpha notes must name the source commit");
  return template.replaceAll("{{SOURCE_SHA}}", sourceSha);
}

async function runCli([command, argument]) {
  const appRoot = resolve(import.meta.dirname, "..");
  const releaseDir = join(appRoot, "release");
  const readVersion = () => JSON.parse(readFileSync(join(appRoot, "package.json"), "utf8")).version;
  if (command === "--check-open") {
    await checkExceptionOpen({ repository: process.env.GITHUB_REPOSITORY, token: process.env.GITHUB_TOKEN });
    if (process.env.GITHUB_OUTPUT) {
      appendFileSync(process.env.GITHUB_OUTPUT, `version=${UNSIGNED_ALPHA_VERSION}\ntag=${UNSIGNED_ALPHA_TAG}\n`);
    }
  } else if (command === "--stage") {
    stageReleaseVersionFiles({ repoRoot: resolve(appRoot, "..", ".."), version: UNSIGNED_ALPHA_VERSION });
  } else if (command === "--verify") {
    const { platform, arch } = process;
    verifyUnsignedAlphaArtifact({ platform, arch, version: readVersion(), releaseDir });
  } else if (command === "--checksums") {
    assertUnsignedAlphaVersion(readVersion());
    writeChecksumManifest({
      releaseDir,
      outputPath: join(releaseDir, CHECKSUMS),
      expectedVersion: UNSIGNED_ALPHA_VERSION,
    });
  } else if (command === "--check-assets" && argument) {
    assertAlphaAssets(resolve(argument));
  } else if (command === "--notes" && argument) {
    process.stdout.write(renderAlphaNotes(readFileSync(resolve(argument), "utf8"), process.env.ORKWORKS_SOURCE_SHA));
  } else {
    throw new Error("unsupported unsigned alpha command");
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  await runCli(process.argv.slice(2));
}
