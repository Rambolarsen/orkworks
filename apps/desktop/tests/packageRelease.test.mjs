import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { load as yamlLoad } from "js-yaml";

import {
  createReleaseBuildPlan,
  electronBuilderInvocation,
  sidecarFeatures,
} from "../scripts/packageReleaseConfig.mjs";

// Match a workflow step by action name so a version bump (Dependabot) does not break lookups.
function usesAction(step, action) {
  return typeof step.uses === "string" && step.uses.startsWith(`${action}@`);
}

const desktopRoot = resolve(import.meta.dirname, "..");
const releaseWorkflowPath = resolve(desktopRoot, "..", "..", ".github", "workflows", "release.yml");
const mainCiWorkflowPath = resolve(desktopRoot, "..", "..", ".github", "workflows", "main-ci.yml");

function findStep(job, name) {
  return job.steps.find((step) => step.name === name);
}

test("Main CI can validate one immutable caller-provided source", () => {
  const workflow = yamlLoad(readFileSync(mainCiWorkflowPath, "utf8"));

  assert.deepEqual(workflow.on.push.branches, ["main"]);
  assert.deepEqual(workflow.on.schedule, [{ cron: "0 5 * * *" }]);
  assert.notEqual(workflow.on.workflow_dispatch, undefined);
  assert.deepEqual(workflow.on.workflow_call.inputs.source_sha, {
    description: "Immutable commit to validate; event SHA when omitted",
    required: false,
    type: "string",
    default: "",
  });
  for (const job of Object.values(workflow.jobs)) {
    const checkout = job.steps.find((step) => usesAction(step, "actions/checkout"));
    assert.equal(checkout.with.ref, "${{ inputs.source_sha || github.sha }}");
  }
  assert.doesNotMatch(readFileSync(mainCiWorkflowPath, "utf8"), /git (?:rev-parse|ls-remote).*main/i);
});

test("electron-builder config declares signed release targets", () => {
  const config = yamlLoad(
    readFileSync(resolve(desktopRoot, "electron-builder.yml"), "utf8"),
  );

  assert.deepEqual(config.publish, {
    provider: "github",
    owner: "Rambolarsen",
    repo: "orkworks",
  });
  assert.deepEqual(config.mac.target, ["dmg", "zip"]);
  assert.equal(config.dmg.writeUpdateInfo, false);
  assert.equal(config.mac.notarize, true);
  assert.equal(config.mac.hardenedRuntime, true);
  assert.deepEqual(config.mac.binaries, ["Contents/Resources/orkworksd"]);
  assert.equal(config.mac.forceCodeSigning, true);
  assert.deepEqual(config.win.target, ["nsis"]);
  assert.equal(config.win.verifyUpdateCodeSignature, true);
  assert.equal(config.win.forceCodeSigning, true);
  assert.equal(config.win.publisherName, undefined);
  assert.deepEqual(config.win.publish, {
    provider: "github",
    owner: "Rambolarsen",
    repo: "orkworks",
  });
});

test("the canonical release config passes the installed electron-builder schema", async () => {
  const require = createRequire(import.meta.url);
  const builderRequire = createRequire(require.resolve("electron-builder/package.json"));
  const libraryRequire = createRequire(builderRequire.resolve("app-builder-lib/package.json"));
  const { validateConfiguration } = libraryRequire("./out/util/config/config.js");
  const config = yamlLoad(readFileSync(resolve(desktopRoot, "electron-builder.yml"), "utf8"));

  await validateConfiguration(config, { isEnabled: false });
});

test("electron-builder can parse and rewrite a macOS bundle plist", () => {
  const require = createRequire(import.meta.url);
  const builderRequire = createRequire(require.resolve("electron-builder/package.json"));
  const libraryRequire = createRequire(builderRequire.resolve("app-builder-lib/package.json"));
  const plist = libraryRequire("plist");
  const source = '<plist version="1.0"><dict><key>CFBundleName</key><string>OrkWorks</string></dict></plist>';
  const info = plist.parse(source);
  info.CFBundleVersion = "42";

  assert.deepEqual(plist.parse(plist.build(info)), {
    CFBundleName: "OrkWorks",
    CFBundleVersion: "42",
  });
});

test("macOS entitlements allow the sidecar runtime requirements", () => {
  for (const filename of [
    "build/entitlements.mac.plist",
    "build/entitlements.mac.inherit.plist",
  ]) {
    const entitlements = readFileSync(resolve(desktopRoot, filename), "utf8");

    assert.match(
      entitlements,
      /<key>com\.apple\.security\.cs\.allow-jit<\/key>\s*<true\/>/,
    );
    assert.doesNotMatch(
      entitlements,
      /com\.apple\.security\.cs\.allow-unsigned-executable-memory/,
    );
  }
});

test("desktop package declares the GitHub repository for release metadata", () => {
  const packageJson = JSON.parse(
    readFileSync(resolve(import.meta.dirname, "..", "package.json"), "utf8"),
  );

  assert.deepEqual(packageJson.repository, {
    type: "git",
    url: "https://github.com/Rambolarsen/orkworks.git",
  });
});

test("release packaging invokes electron-builder's local CLI through Node", () => {
  assert.deepEqual(
    electronBuilderInvocation("node", "/app/node_modules/electron-builder/cli.js", {
      builderTarget: "win",
      electronArch: "x64",
    }),
    {
      command: "node",
      args: ["/app/node_modules/electron-builder/cli.js", "--win", "--x64", "--publish", "never"],
    },
  );
});

test("nightly packaging fixes the updater channel and native versions", () => {
  assert.deepEqual(
    electronBuilderInvocation("node", "/app/node_modules/electron-builder/cli.js", {
      builderTarget: "mac",
      electronArch: "arm64",
    }, {
      channel: "nightly",
      buildVersion: "2026.258.42.2",
      macBundleVersion: "1.41.2",
    }),
    {
      command: "node",
      args: [
        "/app/node_modules/electron-builder/cli.js",
        "--mac",
        "--arm64",
        "--publish",
        "never",
        "--config.publish.channel=nightly",
        "--config.mac.publish.channel=nightly",
        "--config.generateUpdatesFilesForAllChannels=false",
        "--config.buildVersion=2026.258.42.2",
        "--config.mac.bundleVersion=1.41.2",
      ],
    },
  );
});

test("nightly packaging rejects missing native versions and unknown channels", () => {
  const plan = { builderTarget: "win", electronArch: "x64" };
  assert.throws(
    () => electronBuilderInvocation("node", "/builder", plan, { channel: "nightly" }),
    /build version/i,
  );
  assert.throws(
    () => electronBuilderInvocation("node", "/builder", plan, { channel: "beta" }),
    /release channel/i,
  );
});

test("macOS x64 release plan uses the x64 Rust target", () => {
  assert.deepEqual(createReleaseBuildPlan("darwin", "x64"), [
    {
      builderTarget: "mac",
      electronArch: "x64",
      rustTarget: "x86_64-apple-darwin",
      sidecarBinaryName: "orkworksd",
    },
  ]);
});

test("macOS arm64 release plan uses the arm64 Rust target", () => {
  assert.deepEqual(createReleaseBuildPlan("darwin", "arm64"), [
    {
      builderTarget: "mac",
      electronArch: "arm64",
      rustTarget: "aarch64-apple-darwin",
      sidecarBinaryName: "orkworksd",
    },
  ]);
});

test("only signed macOS arm64 packages can store sessions in SQLite", () => {
  const features = (platform, arch, channel) =>
    createReleaseBuildPlan(platform, arch).map((step) => sidecarFeatures(step, channel));

  assert.deepEqual(features("darwin", "arm64", "latest"), [["vendored-git", "sqlite-activation"]]);
  assert.deepEqual(features("darwin", "arm64", "nightly"), [["vendored-git", "sqlite-activation"]]);
  assert.deepEqual(features("darwin", "arm64", "unsigned-alpha"), [["vendored-git"]]);
  assert.deepEqual(features("darwin", "x64", "latest"), [["vendored-git"]]);
  assert.deepEqual(features("win32", "x64", "latest"), [[]]);
  assert.deepEqual(features("linux", "x64", "latest"), [[]]);
});

test("Windows release plan uses the .exe sidecar", () => {
  assert.deepEqual(createReleaseBuildPlan("win32", "x64"), [
    {
      builderTarget: "win",
      electronArch: "x64",
      rustTarget: "x86_64-pc-windows-msvc",
      sidecarBinaryName: "orkworksd.exe",
    },
  ]);
});

test("Linux release plan uses the Linux GNU target", () => {
  assert.deepEqual(createReleaseBuildPlan("linux", "x64"), [
    {
      builderTarget: "linux",
      electronArch: "x64",
      rustTarget: "x86_64-unknown-linux-gnu",
      sidecarBinaryName: "orkworksd",
    },
  ]);
});

test("release workflow smoke-tests Windows installers before upload", () => {
  const workflow = yamlLoad(readFileSync(releaseWorkflowPath, "utf8"));
  const buildJob = workflow.jobs.build;
  const names = buildJob.steps.map((step) => step.name).filter(Boolean);
  const verifyIndex = names.indexOf("Verify packaged artifact");
  const smokeIndex = names.indexOf("Smoke-test Windows installer");
  const uploadIndex = names.indexOf("Upload artifacts");

  assert.ok(verifyIndex < smokeIndex);
  assert.ok(smokeIndex < uploadIndex);
  assert.equal(
    findStep(buildJob, "Verify packaged artifact").run,
    "pnpm verify:release:pre-checksum",
  );
  assert.equal(findStep(buildJob, "Smoke-test Windows installer").run, "pnpm smoke:windows-installer");
  assert.match(findStep(buildJob, "Smoke-test Windows installer").if, /matrix\.target == ['"]win['"]/);

  const qualifyIndex = names.indexOf("Qualify packaged privacy recovery");
  assert.ok(verifyIndex < qualifyIndex, "packaged privacy qualification must run after artifact verification");
  assert.ok(qualifyIndex < uploadIndex, "packaged privacy qualification must run before artifact upload");
  assert.match(findStep(buildJob, "Qualify packaged privacy recovery").run, /pnpm qualify:packaged-privacy/);
});

test("privacy deadlines run daily and on the pinned source before each release", () => {
  const workflows = resolve(desktopRoot, "../../.github/workflows");
  const load = (name) => yamlLoad(readFileSync(resolve(workflows, name), "utf8"));
  const daily = load("quarterly-privacy.yml");
  const release = load("release.yml").jobs;
  const alpha = load("unsigned-alpha.yml").jobs;
  const command = "python3 -B scripts/privacy_review.py --quarterly";
  assert.deepEqual(daily.on.schedule, [{ cron: "17 8 * * *" }]);
  assert.ok(daily.jobs.register.steps.some((step) => step.run === command));
  for (const [job, boundary, ref] of [
    [release.preflight, "Install release contract dependencies", "${{ github.sha }}"],
    [alpha.preflight, "Install release contract dependencies", "${{ github.sha }}"],
    [release.publish_stable, "Publish draft GitHub Release", "${{ github.sha }}"],
    [release.publish_nightly, "Mint nightly release token", "${{ needs.preflight.outputs.source_sha }}"],
    [alpha.draft, "Create draft prerelease", "${{ github.sha }}"],
  ]) {
    const checkout = job.steps.find((step) => usesAction(step, "actions/checkout"));
    assert.equal(checkout.with.ref, ref);
    const check = job.steps.find((step) => step.run === command);
    assert.ok(job.steps.indexOf(checkout) < job.steps.indexOf(check));
    assert.ok(job.steps.indexOf(check) < job.steps.indexOf(findStep(job, boundary)));
    assert.equal(check.if, undefined);
    assert.equal(check["continue-on-error"], undefined);
    assert.equal(check["working-directory"], checkout.with.path);
  }
});

test("release workflow freezes and validates stable or nightly sources before signing", () => {
  const source = readFileSync(releaseWorkflowPath, "utf8");
  const workflow = yamlLoad(source);

  assert.deepEqual(workflow.on.push.tags, ["v*", "!v*-nightly.*", "!v*-alpha.*"]);
  assert.deepEqual(workflow.on.schedule, [{ cron: "23 3 * * *" }]);
  assert.notEqual(workflow.on.workflow_dispatch, undefined);
  assert.equal(workflow.concurrency["cancel-in-progress"], false);
  assert.match(workflow.concurrency.group, /nightly-release/);
  assert.equal(workflow.jobs.preflight.permissions.contents, "read");
  assert.equal(workflow.jobs.prepare_nightly.environment, "release");
  assert.equal(workflow.jobs.build.environment, "release");
  assert.equal(workflow.jobs.publish_stable.environment, "release");
  assert.equal(workflow.jobs.publish_nightly.environment, "release");
  assert.equal(workflow.jobs.validate.uses, "./.github/workflows/main-ci.yml");
  assert.equal(workflow.jobs.validate.with.source_sha, "${{ needs.preflight.outputs.source_sha }}");
  assert.deepEqual(workflow.jobs.build.needs, ["preflight", "prepare_nightly", "validate"]);
  assert.equal(
    workflow.jobs.build.steps.find((step) => usesAction(step, "actions/checkout")).with.ref,
    "${{ needs.preflight.outputs.source_sha }}",
  );
  assert.match(source, /refs\/heads\/main/);
  assert.doesNotMatch(source, /secrets\.RELEASE_GITHUB_TOKEN/);
  assert.match(source, /prepareDailyRelease\.mjs/);
  assert.match(source, /publishDailyRelease\.mjs/);
  assert.match(source, /ORKWORKS_RELEASE_CHANNEL/);
  assert.match(source, /nightly\*\.yml/);
  assert.match(findStep(workflow.jobs.publish_nightly, "Assemble exact nightly assets").run, /uniq -d/);
});

test("nightly release jobs mint a repository-scoped token beside each release script", () => {
  const workflow = yamlLoad(readFileSync(releaseWorkflowPath, "utf8"));
  for (const [jobName, stepName] of [
    ["prepare_nightly", "Prepare immutable nightly release"],
    ["publish_nightly", "Validate and publish nightly prerelease"],
  ]) {
    const job = workflow.jobs[jobName];
    const script = findStep(job, stepName);
    const mint = job.steps[job.steps.indexOf(script) - 1];

    assert.equal(job.environment, "release");
    assert.equal(job.permissions.contents, "read");
    assert.match(mint.uses, /^actions\/create-github-app-token@[0-9a-f]{40}$/);
    assert.deepEqual(mint.with, {
      "client-id": "${{ vars.RELEASE_APP_CLIENT_ID }}",
      "private-key": "${{ secrets.RELEASE_APP_PRIVATE_KEY }}",
      owner: "${{ github.repository_owner }}",
      repositories: "${{ github.event.repository.name }}",
      "permission-contents": "write",
      "permission-workflows": "write",
    });
    assert.equal(script.env.RELEASE_GITHUB_TOKEN, `\${{ steps.${mint.id}.outputs.token }}`);
  }

  for (const [name, job] of Object.entries(workflow.jobs)) {
    if (name === "prepare_nightly" || name === "publish_nightly") continue;
    assert.doesNotMatch(JSON.stringify(job), /RELEASE_APP_PRIVATE_KEY|create-github-app-token/);
  }
});

test("release workflow rejects non-main manual dispatches before checkout or install", () => {
  const workflow = yamlLoad(readFileSync(releaseWorkflowPath, "utf8"));
  const preflight = workflow.jobs.preflight;
  const guard = preflight.steps[0];
  const checkout = preflight.steps.find((step) => usesAction(step, "actions/checkout"));

  assert.equal(preflight.if, undefined);
  assert.match(guard.name, /reject non-main nightly/i);
  assert.match(guard.if, /github\.event_name != 'push'/);
  assert.match(guard.if, /github\.ref != 'refs\/heads\/main'/);
  assert.match(guard.run, /exit 1/);
  assert.ok(preflight.steps.indexOf(guard) < preflight.steps.indexOf(checkout));
  assert.equal(checkout.with["persist-credentials"], false);
});

test("release workflow skips Main CI for an already-published nightly", () => {
  const workflow = yamlLoad(readFileSync(releaseWorkflowPath, "utf8"));
  const validate = workflow.jobs.validate;

  assert.deepEqual(validate.needs, ["preflight", "prepare_nightly"]);
  assert.match(validate.if, /always\(\)/);
  assert.match(validate.if, /needs\.preflight\.result == 'success'/);
  assert.match(validate.if, /github\.event_name == 'push'/);
  assert.match(validate.if, /needs\.prepare_nightly\.result == 'success'/);
  assert.match(validate.if, /needs\.prepare_nightly\.outputs\.should_build == 'true'/);
});

test("release workflow protects platform jobs and maps only their signing credentials", () => {
  const source = readFileSync(releaseWorkflowPath, "utf8");
  const workflow = yamlLoad(source);
  const buildJob = workflow.jobs.build;

  assert.deepEqual(workflow.permissions, { contents: "read" });
  assert.equal(buildJob.environment, "release");
  assert.deepEqual(findStep(buildJob, "Package macOS (electron-builder)").env, {
    CSC_LINK: "${{ secrets.MAC_CSC_LINK }}",
    CSC_KEY_PASSWORD: "${{ secrets.MAC_CSC_KEY_PASSWORD }}",
    APPLE_API_KEY_ID: "${{ secrets.APPLE_API_KEY_ID }}",
    APPLE_API_ISSUER: "${{ secrets.APPLE_API_ISSUER }}",
    APPLE_TEAM_ID: "${{ secrets.APPLE_TEAM_ID }}",
  });
  assert.deepEqual(findStep(buildJob, "Package Windows (electron-builder)").env, {
    WIN_CSC_LINK: "${{ secrets.WIN_CSC_LINK }}",
    WIN_CSC_KEY_PASSWORD: "${{ secrets.WIN_CSC_KEY_PASSWORD }}",
    WIN_EXPECTED_PUBLISHER: "${{ vars.WIN_EXPECTED_PUBLISHER }}",
  });
  assert.match(
    findStep(buildJob, "Package Windows (electron-builder)").run,
    /config\.win\.publisherName = \[process\.env\.WIN_EXPECTED_PUBLISHER\]/,
  );
  const windowsPackageRun = findStep(buildJob, "Package Windows (electron-builder)").run;
  assert.ok(
    windowsPackageRun.indexOf("config.win.publisherName")
      < windowsPackageRun.indexOf("pnpm package:release"),
  );
  assert.equal(
    findStep(buildJob, "Verify native Windows signatures").env.WIN_EXPECTED_PUBLISHER,
    "${{ vars.WIN_EXPECTED_PUBLISHER }}",
  );
  assert.equal(
    findStep(buildJob, "Smoke-test Windows installer").env.WIN_EXPECTED_PUBLISHER,
    "${{ vars.WIN_EXPECTED_PUBLISHER }}",
  );
  assert.doesNotMatch(source, /\bGH_TOKEN\b/);
  assert.deepEqual(workflow.jobs.publish_stable.permissions, { contents: "write" });
  assert.deepEqual(workflow.jobs.prepare_nightly.permissions, { contents: "read" });
  assert.deepEqual(workflow.jobs.publish_nightly.permissions, { contents: "read" });
});

test("release workflow materializes the App Store Connect API key as a temporary path", () => {
  const source = readFileSync(releaseWorkflowPath, "utf8");
  const workflow = yamlLoad(source);
  const buildJob = workflow.jobs.build;
  const names = buildJob.steps.map((step) => step.name).filter(Boolean);
  const prepareStep = findStep(buildJob, "Prepare App Store Connect API key");
  const packageStep = findStep(buildJob, "Package macOS (electron-builder)");
  const cleanupStep = findStep(buildJob, "Clean up App Store Connect API key");

  assert.ok(prepareStep, "missing API key preparation step");
  assert.ok(cleanupStep, "missing API key cleanup step");
  assert.ok(names.indexOf(prepareStep.name) < names.indexOf(packageStep.name));
  assert.ok(names.indexOf(packageStep.name) < names.indexOf(cleanupStep.name));
  assert.match(prepareStep.if, /matrix\.target == ['"]mac['"]/);
  assert.deepEqual(prepareStep.env, {
    APPLE_API_KEY_BASE64: "${{ secrets.APPLE_API_KEY }}",
  });
  assert.match(prepareStep.run, /KEY_PATH="\$RUNNER_TEMP\/orkworks-app-store-connect\.p8"/);
  assert.match(prepareStep.run, /base64 --decode > "\$KEY_PATH"/);
  assert.match(prepareStep.run, /chmod 600 "\$KEY_PATH"/);
  assert.match(
    prepareStep.run,
    /printf 'APPLE_API_KEY=%s\\n' "\$KEY_PATH" >> "\$GITHUB_ENV"/,
  );
  assert.doesNotMatch(prepareStep.run, /echo .*APPLE_API_KEY_BASE64/);

  assert.match(packageStep.run, /test -f "\$APPLE_API_KEY"/);
  assert.match(packageStep.run, /trap cleanup EXIT/);
  assert.match(packageStep.run, /rm -f -- "\$APPLE_API_KEY"/);
  assert.ok(packageStep.run.indexOf('test -f "$APPLE_API_KEY"') < packageStep.run.indexOf("pnpm package:release"));
  assert.match(cleanupStep.if, /always\(\).*matrix\.target == ['"]mac['"]/);
  assert.match(cleanupStep.run, /rm -f -- "\$APPLE_API_KEY"/);
  assert.doesNotMatch(source, /APPLE_API_KEY:\s*\$\{\{ secrets\.APPLE_API_KEY \}\}/);
});

test("release workflow verifies real artifacts, creates checksums, and uploads only release files", () => {
  const workflow = yamlLoad(readFileSync(releaseWorkflowPath, "utf8"));
  const expectedUploadPath = [
    "apps/desktop/release/OrkWorks-*",
    "apps/desktop/release/${{ env.ORKWORKS_RELEASE_CHANNEL }}*.yml",
    "apps/desktop/release/*.blockmap",
    "apps/desktop/release/SHA256SUMS.txt",
  ].join("\n");

  const job = workflow.jobs.build;
  const names = job.steps.map((step) => step.name).filter(Boolean);
  const releaseVerifyIndex = names.indexOf("Verify packaged artifact");
  const smokeIndex = names.indexOf("Smoke-test Windows installer");
  const checksumIndex = names.indexOf("Generate release checksums");
  const finalVerifyIndex = names.indexOf("Verify checksummed release artifact");
  const uploadIndex = names.indexOf("Upload artifacts");

  for (const packageStep of ["Package macOS (electron-builder)", "Package Windows (electron-builder)"]) {
    assert.ok(names.indexOf(packageStep) < releaseVerifyIndex);
  }
  for (const nativeStep of ["Verify native macOS signatures", "Verify native Windows signatures"]) {
    assert.ok(releaseVerifyIndex < names.indexOf(nativeStep));
    assert.ok(names.indexOf(nativeStep) < checksumIndex);
  }
  assert.ok(smokeIndex < checksumIndex);
  assert.ok(checksumIndex < finalVerifyIndex);
  assert.ok(finalVerifyIndex < uploadIndex);
  assert.match(findStep(job, "Package macOS (electron-builder)").run, /pnpm package:release/);
  assert.match(findStep(job, "Package Windows (electron-builder)").run, /pnpm package:release/);
  assert.equal(findStep(job, "Generate release checksums").run, "pnpm checksum:release");
  assert.equal(findStep(job, "Verify packaged artifact").run, "pnpm verify:release:pre-checksum");
  assert.equal(findStep(job, "Verify checksummed release artifact").run, "pnpm verify:release");
  assert.equal(findStep(job, "Upload artifacts").with.path.trim(), expectedUploadPath);

  const macVerification = findStep(job, "Verify native macOS signatures").run;
  assert.match(macVerification, /codesign --verify --deep --strict --verbose=2/);
  assert.match(macVerification, /spctl --assess --type execute/);
  assert.match(macVerification, /xcrun stapler validate "\$app_path"/);
  assert.doesNotMatch(macVerification, /stapler validate "\$DMG_PATH"/);
  assert.match(macVerification, /hdiutil attach .* -readonly/);
  assert.match(macVerification, /trap .*EXIT/);
  assert.match(macVerification, /TEMP_ROOT="\$\(mktemp -d\)"/);
  assert.ok(macVerification.indexOf("trap cleanup EXIT") < macVerification.indexOf("mkdir -p"));
  assert.match(macVerification, /ditto -x -k/);
  assert.match(macVerification, /OrkWorks-\$\{VERSION\}-mac-arm64\.dmg/);
  assert.match(macVerification, /OrkWorks-\$\{VERSION\}-mac-arm64\.zip/);

  const windowsVerification = findStep(job, "Verify native Windows signatures").run;
  assert.match(windowsVerification, /signtool.*verify \/pa \/all \/v/is);
  assert.match(windowsVerification, /Get-AuthenticodeSignature/);
  assert.match(
    windowsVerification,
    /GetNameInfo\(\[System\.Security\.Cryptography\.X509Certificates\.X509NameType\]::SimpleName, \$false\)/,
  );
  assert.match(windowsVerification, /\$publisher -ne \$env:WIN_EXPECTED_PUBLISHER/);
  assert.match(windowsVerification, /OrkWorks-\$version-win-x64\.exe/i);
  assert.match(windowsVerification, /win-unpacked[\\/]OrkWorks\.exe/i);
  assert.match(windowsVerification, /win-unpacked[\\/]resources[\\/]orkworksd\.exe/i);
  assert.match(windowsVerification, /app-update\.yml/);
  assert.match(windowsVerification, /yaml\.load/);
  assert.match(windowsVerification, /publisherName\.length !== 1/);
  assert.match(
    windowsVerification,
    /metadata\.publisherName\[0\] !== process\.env\.WIN_EXPECTED_PUBLISHER/,
  );
  assert.doesNotMatch(windowsVerification, /\.Contains\(/);

  const stablePublish = workflow.jobs.publish_stable;
  assert.equal(stablePublish.needs, "build");
  const publishNames = stablePublish.steps.map((step) => step.name).filter(Boolean);
  const downloadStep = stablePublish.steps.find((step) => usesAction(step, "actions/download-artifact"));
  const assembleStep = findStep(stablePublish, "Assemble release assets");
  assert.equal(downloadStep.with["merge-multiple"], false);
  assert.match(assembleStep.run, /release-mac-arm64\/SHA256SUMS\.txt/);
  assert.match(assembleStep.run, /release-win-x64\/SHA256SUMS\.txt/);
  assert.match(assembleStep.run, /sort > artifacts\/publish\/SHA256SUMS\.txt/);
  const metadataAssertion = findStep(stablePublish, "Assert platform update metadata").run;
  assert.match(metadataAssertion, /^test -f artifacts\/publish\/latest-mac\.yml$/m);
  assert.match(metadataAssertion, /^test -f artifacts\/publish\/latest\.yml$/m);
  assert.ok(publishNames.indexOf("Assemble release assets") < publishNames.indexOf("Assert platform update metadata"));
  assert.ok(publishNames.indexOf("Assert platform update metadata") < publishNames.indexOf("Publish draft GitHub Release"));
});

test("desktop package exposes deterministic release checksum generation", () => {
  const packageJson = JSON.parse(readFileSync(resolve(desktopRoot, "package.json"), "utf8"));
  assert.equal(
    packageJson.scripts["verify:release:pre-checksum"],
    "node scripts/verifyReleaseArtifact.mjs --pre-checksum",
  );
  assert.equal(packageJson.scripts["checksum:release"], "node scripts/releaseMetadata.mjs --checksums");
});
