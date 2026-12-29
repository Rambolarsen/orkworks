import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import { homedir, tmpdir } from "node:os";
import { basename, join, resolve, toNamespacedPath } from "node:path";
import { pathToFileURL } from "node:url";

import { createReleaseArtifactExpectation } from "./verifyReleaseArtifact.mjs";

const packageJsonPath = join(import.meta.dirname, "..", "package.json");
const PROXY_ENV_KEYS = [
  "HTTP_PROXY",
  "HTTPS_PROXY",
  "ALL_PROXY",
  "NO_PROXY",
  "http_proxy",
  "https_proxy",
  "all_proxy",
  "no_proxy",
  "NODE_USE_ENV_PROXY",
  "NODE_OPTIONS",
];

function stripProxyEnv(env) {
  const cleaned = { ...env };
  for (const key of PROXY_ENV_KEYS) {
    delete cleaned[key];
  }
  return cleaned;
}

export function resolvePackagedAppLayout(platform, appDir) {
  if (platform === "darwin") {
    const resourcesDir = join(appDir, "Contents", "Resources");
    return {
      platform,
      appDir,
      appBinary: join(appDir, "Contents", "MacOS", "OrkWorks"),
      resourcesDir,
      sidecarBinary: join(resourcesDir, "orkworksd"),
      asarPath: join(resourcesDir, "app.asar"),
      scriptsDir: join(resourcesDir, "scripts"),
      knowledgeDir: join(resourcesDir, "knowledge"),
    };
  }
  if (platform === "win32") {
    const resourcesDir = join(appDir, "resources");
    return {
      platform,
      appDir,
      appBinary: join(appDir, "OrkWorks.exe"),
      resourcesDir,
      sidecarBinary: join(resourcesDir, "orkworksd.exe"),
      asarPath: join(resourcesDir, "app.asar"),
      scriptsDir: join(resourcesDir, "scripts"),
      knowledgeDir: join(resourcesDir, "knowledge"),
    };
  }
  throw new Error(`Packaged privacy recovery qualification supports macOS and Windows only (got ${platform})`);
}

export function assertPackagedLayout(layout, fsModule = fs) {
  for (const [label, path, kind] of [
    ["packaged app directory", layout.appDir, "dir"],
    ["packaged Electron executable", layout.appBinary, "file"],
    ["packaged Rust sidecar", layout.sidecarBinary, "file"],
    ["packaged app.asar", layout.asarPath, "file"],
    ["packaged hook scripts", layout.scriptsDir, "dir"],
    ["packaged knowledge resources", layout.knowledgeDir, "dir"],
    ["packaged starter knowledge", join(layout.knowledgeDir, "starter.json"), "file"],
    ["packaged knowledge public key", join(layout.knowledgeDir, "public-key.pem"), "file"],
  ]) {
    let stats;
    try {
      stats = fsModule.statSync(path);
    } catch (error) {
      throw new Error(`Packaged qualification prerequisite missing (${label}): ${path}`, { cause: error });
    }
    const ok = kind === "file" ? stats.isFile() && stats.size > 0 : stats.isDirectory();
    if (!ok) {
      throw new Error(`Packaged qualification prerequisite invalid (${label}): ${path}`);
    }
  }
}

export function prepareSidecarProfileRoot({
  platform,
  tempRoot,
  userHome = homedir(),
  env = process.env,
  allowWindowsProfile = false,
  fsModule = fs,
}) {
  if (platform === "darwin") {
    const fakeHome = join(tempRoot, "home");
    fsModule.mkdirSync(fakeHome, { recursive: true, mode: 0o700 });
    return {
      homeDir: fakeHome,
      orkworksDir: join(fakeHome, ".orkworks"),
      cleanupOrkworksDir: false,
      extraEnv: { HOME: fakeHome },
    };
  }
  if (platform === "win32") {
    // On Windows, `dirs::home_dir()` reads SHGetKnownFolderPath(FOLDERID_Profile),
    // which ignores USERPROFILE. Only run against the real profile root when
    // explicitly authorized (or in CI) AND `.orkworks` does not already exist so
    // an existing developer profile can never be modified.
    const ciAuthorized = env.CI === "true" || env.GITHUB_ACTIONS === "true";
    if (!allowWindowsProfile && !ciAuthorized) {
      throw new Error(
        "Refusing to touch Windows user profile .orkworks without --allow-windows-profile or CI=true",
      );
    }
    const orkworksDir = join(userHome, ".orkworks");
    let preExisting = true;
    try {
      fsModule.lstatSync(orkworksDir);
    } catch (error) {
      if (error && typeof error === "object" && error.code === "ENOENT") {
        preExisting = false;
      } else {
        throw error;
      }
    }
    if (preExisting) {
      throw new Error(
        `Refusing to run Windows packaged qualification: ${orkworksDir} already exists`,
      );
    }
    return {
      homeDir: userHome,
      orkworksDir,
      cleanupOrkworksDir: true,
      extraEnv: {},
    };
  }
  throw new Error(`Unsupported platform: ${platform}`);
}

export function verifyNativeCustodyPermissions(privacyDir, {
  platform = process.platform,
  fsModule = fs,
  execFile = execFileSync,
} = {}) {
  const authorityPath = join(privacyDir, "authority.json");
  const lockPath = join(privacyDir, ".lock");
  if (platform === "darwin") {
    const uid = typeof process.getuid === "function" ? process.getuid() : null;
    const dirStats = fsModule.lstatSync(privacyDir);
    assert.equal(dirStats.isSymbolicLink(), false, "privacy directory must not be a symlink");
    assert.equal(dirStats.isDirectory(), true, "privacy path must be a directory");
    assert.equal(dirStats.mode & 0o777, 0o700, "privacy directory must have mode 0700");
    if (uid !== null) assert.equal(dirStats.uid, uid, "privacy directory must be owned by current UID");

    const fileModes = {};
    for (const filePath of [authorityPath, lockPath]) {
      const stats = fsModule.lstatSync(filePath);
      assert.equal(stats.isSymbolicLink(), false, `${basename(filePath)} must not be a symlink`);
      assert.equal(stats.isFile(), true, `${basename(filePath)} must be a regular file`);
      assert.equal(stats.nlink, 1, `${basename(filePath)} must have nlink === 1`);
      assert.equal(stats.mode & 0o777, 0o600, `${basename(filePath)} must have mode 0600`);
      if (uid !== null) assert.equal(stats.uid, uid, `${basename(filePath)} must be owned by current UID`);
      fileModes[basename(filePath)] = `0${(stats.mode & 0o777).toString(8)}`;
    }
    return {
      platform,
      privacyDirMode: `0${(dirStats.mode & 0o777).toString(8)}`,
      fileModes,
      ownerUid: uid,
    };
  }
  if (platform === "win32") {
    const inspectScript = [
      "$ErrorActionPreference = 'Stop'",
      "$currentSid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value",
      "$results = @()",
      "foreach ($p in @($env:ORKWORKS_CUSTODY_DIR, $env:ORKWORKS_CUSTODY_DOC, $env:ORKWORKS_CUSTODY_LOCK)) {",
      "  $item = Get-Item -LiteralPath $p -Force",
      "  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { throw ('Reparse point detected: ' + $p) }",
      "  $acl = Get-Acl -LiteralPath $p",
      "  $ownerSid = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value",
      "  $rules = @($acl.Access | ForEach-Object {",
      "    $sid = $_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value",
      "    [pscustomobject]@{ sid = $sid; rights = [string]$_.FileSystemRights; type = [string]$_.AccessControlType; inherited = [bool]$_.IsInherited }",
      "  })",
      "  $results += [pscustomobject]@{ path = $p; ownerSid = $ownerSid; currentSid = $currentSid; protected = [bool]$acl.AreAccessRulesProtected; rules = $rules }",
      "}",
      "$results | ConvertTo-Json -Depth 6 -Compress",
    ].join("; ");
    const raw = execFile("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", inspectScript], {
      encoding: "utf8",
      env: {
        ...process.env,
        ORKWORKS_CUSTODY_DIR: privacyDir,
        ORKWORKS_CUSTODY_DOC: authorityPath,
        ORKWORKS_CUSTODY_LOCK: lockPath,
      },
      stdio: ["ignore", "pipe", "pipe"],
      shell: false,
      windowsHide: true,
    });
    const entries = JSON.parse(raw);
    assert.ok(Array.isArray(entries) && entries.length === 3, "expected 3 Windows custody ACL entries");
    for (const entry of entries) {
      assert.equal(entry.protected, true, `DACL must be protected on ${entry.path}`);
      assert.equal(entry.ownerSid, entry.currentSid, `owner SID mismatch on ${entry.path}`);
      assert.ok(Array.isArray(entry.rules) && entry.rules.length === 1, `expected single-ACE private DACL on ${entry.path}`);
      assert.equal(entry.rules[0].sid, entry.currentSid, `ACE SID must match current user on ${entry.path}`);
      assert.equal(entry.rules[0].type, "Allow", `ACE must be Allow on ${entry.path}`);
      assert.equal(entry.rules[0].inherited, false, `ACE must not be inherited on ${entry.path}`);
    }
    return {
      platform,
      protectedAclCount: entries.length,
      singleUserSidVerified: true,
    };
  }
  throw new Error(`Unsupported platform for custody verification: ${platform}`);
}

export function verifyAuthorityDocumentContent(privacyDir, forbiddenMarkers = [], fsModule = fs) {
  const docPath = join(privacyDir, "authority.json");
  const raw = fsModule.readFileSync(docPath, "utf8");
  for (const marker of forbiddenMarkers) {
    assert.equal(raw.includes(marker), false, `authority.json must not contain sensitive marker: ${marker}`);
  }
  const parsed = JSON.parse(raw);
  assert.equal(parsed.version, 1, "authority document version must be 1");
  assert.ok(Array.isArray(parsed.grants), "authority document grants must be an array");
  return {
    bytes: Buffer.byteLength(raw, "utf8"),
    version: parsed.version,
    grantCount: parsed.grants.length,
  };
}

function startMockOllamaServer() {
  let verifyProbes = 0;
  let unexpectedGenerateCalls = 0;
  let allowVerifyProbe = false;

  const server = http.createServer((req, res) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => {
      if (req.method === "GET" && req.url === "/api/tags") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({
          models: [{ name: "synthetic-model", model: "synthetic-model" }],
        }));
        return;
      }
      if (req.method === "POST" && req.url === "/api/generate") {
        if (allowVerifyProbe) {
          verifyProbes += 1;
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(JSON.stringify({
            response: JSON.stringify({ observedStatus: "working", confidence: 0.9 }),
            done: true,
          }));
          return;
        }
        unexpectedGenerateCalls += 1;
        res.writeHead(500, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ error: "unexpected model dispatch outside setup probe" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });
  });

  return new Promise((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      assert.ok(address && typeof address === "object");
      resolvePromise({
        baseUrl: `http://127.0.0.1:${address.port}`,
        setAllowVerifyProbe(allowed) { allowVerifyProbe = allowed; },
        stats: () => ({ verifyProbes, unexpectedGenerateCalls }),
        close: () => new Promise((closeResolve) => server.close(() => closeResolve())),
      });
    });
  });
}

async function spawnPackagedSidecar(sidecarBinary, { cwd, env, openPlanToken, rendererToken }) {
  const child = spawn(sidecarBinary, [], {
    cwd,
    stdio: ["ignore", "pipe", "pipe"],
    env: {
      ...stripProxyEnv(env),
      ORKWORKS_OPEN_PLAN_TOKEN: openPlanToken,
      ORKWORKS_RENDERER_TOKEN: rendererToken,
    },
    windowsHide: true,
  });

  let stdout = "";
  let stderr = "";
  const port = await new Promise((resolvePort, rejectPort) => {
    const timer = setTimeout(() => {
      try { child.kill(); } catch {}
      rejectPort(new Error(`Timed out waiting for packaged sidecar port. stderr: ${stderr}`));
    }, 20_000);
    child.stdout.on("data", (chunk) => {
      stdout += chunk.toString("utf8");
      const match = stdout.match(/(?:^|\r?\n)ORKWORKSD_PORT=(\d+)\r?\n/);
      if (match) {
        clearTimeout(timer);
        resolvePort(Number(match[1]));
      }
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk.toString("utf8");
    });
    child.once("exit", (code, signal) => {
      clearTimeout(timer);
      rejectPort(new Error(`Packaged sidecar exited early (code=${code}, signal=${signal}). stderr: ${stderr}`));
    });
  });

  return {
    port,
    stderr: () => stderr,
    stop: async () => {
      if (child.exitCode !== null || child.signalCode !== null) return;
      // A replacement must never race the previous process for the workspace.
      await new Promise((resolveExit, rejectExit) => {
        const killTimer = setTimeout(() => {
          try { child.kill("SIGKILL"); } catch {}
        }, 5_000);
        const deadline = setTimeout(() => rejectExit(new Error("Packaged sidecar did not exit")), 10_000);
        child.once("exit", () => {
          clearTimeout(killTimer);
          clearTimeout(deadline);
          resolveExit();
        });
        child.kill();
      });
    },
  };
}

async function sidecarJson(port, path, { method = "GET", tokenHeader, token, body } = {}) {
  const headers = {};
  if (tokenHeader && token) headers[tokenHeader] = token;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const response = await fetch(`http://127.0.0.1:${port}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.timeout(15_000),
  });
  const text = await response.text();
  let json = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  return {
    status: response.status,
    json,
    text,
  };
}

function runPackagedElectronStage(layout, { stage, mode, userDataDir, port, openPlanToken, mockOllamaUrl, tempRoot }) {
  // Executes the REAL packaged Electron binary (OrkWorks / OrkWorks.exe) with
  // ELECTRON_RUN_AS_NODE=1 loading the compiled dist-electron modules directly
  // from inside resources/app.asar (and verifying native fs-ext ABI).
  const driver = `
    const assert = require("node:assert/strict");
    const fs = require("node:fs");
    const path = require("node:path");
    const [asarPath, stage, mode, userDataDir, portText, openPlanToken, mockOllamaUrl, lockProbePath] = process.argv.slice(1);
    const settingsMemory = require(path.join(asarPath, "dist-electron", "settingsMemory.js"));
    const privacyAuthority = require(path.join(asarPath, "dist-electron", "privacyAuthority.js"));
    const { flockSync } = require(path.join(asarPath, "node_modules", "fs-ext"));

    const fd = fs.openSync(lockProbePath, "a+");
    try { flockSync(fd, "exnb"); flockSync(fd, "un"); } finally { fs.closeSync(fd); }

    const port = Number(portText);
    const primary = settingsMemory.settingsPath(userDataDir);
    const backup = primary + ".backup";
    const selection = { provider: "ollama", model: "synthetic-model", ollamaBaseUrl: mockOllamaUrl };

    (async () => {
      if (stage === "prepare") {
        const next = settingsMemory.settingsWithPeonSelection(settingsMemory.DEFAULT_SETTINGS, selection);
        settingsMemory.writeSettings(userDataDir, next);
        fs.writeFileSync(backup, fs.readFileSync(primary));
        if (mode === "invalid") fs.writeFileSync(primary, "malformed-packaged-primary");
        else fs.rmSync(primary);
      } else if (stage === "ordinary") {
        const owner = settingsMemory.createSettingsRecovery(userDataDir);
        const loaded = settingsMemory.readSettingsWithMigration(userDataDir);
        assert.equal(loaded.source, "primary");
        assert.equal(loaded.migrated, false);
        assert.deepEqual(loaded.settings.providers.peonSelection, selection);
        assert.equal(owner.pending(), false);
        await owner.recover(async () => assert.fail("ordinary startup must not revoke"), () => {});
      } else {
        const originalBackup = fs.readFileSync(backup);
        const assertUnpublished = () => {
          if (mode === "invalid") assert.equal(fs.readFileSync(primary, "utf8"), "malformed-packaged-primary");
          else assert.throws(() => fs.readFileSync(primary), { code: "ENOENT" });
          assert.deepEqual(fs.readFileSync(backup), originalBackup);
        };
        let durableDenial = false;
        const context = { port, token: openPlanToken, signal: new AbortController().signal, assertCurrent() {} };
        const owner = settingsMemory.createSettingsRecovery(
          userDataDir,
          stage === "persist-failure"
            ? () => {
                assert.equal(durableDenial, true);
                assertUnpublished();
                throw new Error("synthetic packaged publication failure");
              }
            : settingsMemory.writeSettings,
        );
        assert.equal(settingsMemory.readSettingsWithMigration(userDataDir).source, "backup");
        assert.equal(owner.pending(), true);
        assert.throws(() => owner.write(settingsMemory.DEFAULT_SETTINGS), /durable Peon revocation/);
        const runRecover = () => owner.recover(async () => {
          assertUnpublished();
          await privacyAuthority.revokePeonBeforePreferenceChange(context);
          durableDenial = true;
          assertUnpublished();
        }, context.assertCurrent);

        if (stage === "persist-failure") {
          await assert.rejects(runRecover(), /synthetic packaged publication failure/);
          assert.equal(durableDenial, true);
          assert.equal(owner.pending(), true);
          assertUnpublished();
        } else if (stage === "commit") {
          await runRecover();
          assert.equal(durableDenial, true);
          assert.equal(owner.pending(), false);
          assert.deepEqual(fs.readFileSync(primary), originalBackup);
        } else {
          throw new Error("unknown stage: " + stage);
        }
      }
      process.stdout.write(JSON.stringify({
        ok: true,
        stage,
        mode,
        electron: process.versions.electron,
        node: process.versions.node,
      }));
    })().catch((err) => {
      console.error(err && err.stack ? err.stack : String(err));
      process.exit(1);
    });
  `;
  const lockProbePath = join(tempRoot, `fs-ext-probe-${stage}-${mode}.lock`);
  const output = execFileSync(
    layout.appBinary,
    ["-e", driver, layout.asarPath, stage, mode, userDataDir, String(port), openPlanToken, mockOllamaUrl, lockProbePath],
    {
      encoding: "utf8",
      env: {
        ...stripProxyEnv(process.env),
        ELECTRON_RUN_AS_NODE: "1",
      },
      stdio: ["ignore", "pipe", "pipe"],
      timeout: 30_000,
      windowsHide: true,
    },
  );
  const parsed = JSON.parse(output.trim());
  assert.equal(parsed.ok, true);
  assert.equal(parsed.stage, stage);
  assert.equal(parsed.mode, mode);
  assert.ok(typeof parsed.electron === "string" && parsed.electron.length > 0, "must run inside packaged Electron runtime");
  return parsed;
}

async function approvePeonViaHttp(port, openPlanToken, mockOllamaUrl) {
  const preview = await sidecarJson(port, "/settings/privacy/peon-disclosure", {
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
  });
  assert.equal(preview.status, 200, `peon disclosure preview failed: ${preview.text}`);
  assert.equal(preview.json.dispatchIntegration, "active");
  assert.equal(preview.json.state, "preview-only");
  assert.equal(preview.json.provider, "ollama");
  assert.equal(preview.json.model, "synthetic-model");
  assert.equal(preview.json.endpoint, mockOllamaUrl);

  const review = await sidecarJson(port, "/settings/privacy/peon-disclosure/review", {
    method: "POST",
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
    body: {},
  });
  assert.equal(review.status, 200, `peon disclosure review failed: ${review.text}`);
  assert.equal(review.json.dispatchIntegration, "active");

  const approved = await sidecarJson(port, "/settings/privacy/authority", {
    method: "POST",
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
    body: {
      action: "approvePeon",
      expectedRevision: review.json.expectedRevision,
      reviewToken: review.json.reviewToken,
    },
  });
  assert.equal(approved.status, 200, `approvePeon failed: ${approved.text}`);
  assert.equal(approved.json.dispatchIntegration, "active");
  assert.equal(approved.json.state, "stored");
  const peonGrant = approved.json.grants.find((grant) => grant.purpose === "peon");
  assert.ok(peonGrant, "expected stored peon grant after approval");
  return { snapshot: approved.json, grant: peonGrant };
}

async function approveTaskmasterManualViaHttp(port, openPlanToken, mockOllamaUrl) {
  const preview = await sidecarJson(port, "/settings/privacy/taskmaster-disclosure", {
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
  });
  assert.equal(preview.status, 200, `taskmaster disclosure preview failed: ${preview.text}`);
  assert.equal(preview.json.dispatchIntegration, "active");
  assert.equal(preview.json.manual?.provider, "ollama");
  assert.equal(preview.json.manual?.endpoint, mockOllamaUrl);

  const review = await sidecarJson(port, "/settings/privacy/taskmaster-disclosure/review", {
    method: "POST",
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
    body: { purpose: "taskmaster_manual" },
  });
  assert.equal(review.status, 200, `taskmaster disclosure review failed: ${review.text}`);
  assert.equal(review.json.dispatchIntegration, "active");

  const approved = await sidecarJson(port, "/settings/privacy/authority", {
    method: "POST",
    tokenHeader: "x-orkworks-open-plan-token",
    token: openPlanToken,
    body: {
      action: "approveTaskmasterManual",
      expectedRevision: review.json.expectedRevision,
      reviewToken: review.json.reviewToken,
    },
  });
  assert.equal(approved.status, 200, `approveTaskmasterManual failed: ${approved.text}`);
  assert.equal(approved.json.dispatchIntegration, "active");
  const tmGrant = approved.json.grants.find((grant) => grant.purpose === "taskmaster_manual");
  assert.ok(tmGrant, "expected stored taskmaster_manual grant after approval");
  return { snapshot: approved.json, grant: tmGrant };
}

// Only the disposable JSON workspace created by the packaged check may be seeded.
// The packaged sidecar is stopped before these writes and performs every deletion.
function rightsFixtureRoot(profileRoot, workspace) {
  const stores = join(profileRoot, "workspaces");
  assert.ok(fs.lstatSync(stores).isDirectory(), "expected a private workspaces folder");
  const entries = fs.readdirSync(stores, { withFileTypes: true }).filter(entry => entry.isDirectory());
  assert.ok(entries.length === 1 && /^[a-f0-9]{16}$/.test(entries[0].name), "expected one disposable workspace");
  const data = join(stores, entries[0].name);
  const origin = JSON.parse(fs.readFileSync(join(data, "origin.json"), "utf8"));
  assert.ok(fs.realpathSync.native(origin.canonical_path) === workspace, "unexpected workspace origin");
  for (const name of ["sessions", "events"]) {
    const folder = join(data, name);
    assert.ok(fs.lstatSync(folder).isDirectory() && fs.readdirSync(folder).length === 0,
      "expected empty private session and event folders");
  }
  return data;
}

function seedEndedSession(data, workspace, label) {
  const id = randomBytes(16).toString("hex");
  const marker = randomBytes(16).toString("hex");
  const now = new Date().toISOString();
  const metadata = join(data, "sessions", id + ".json");
  const replay = join(data, "events", id + ".terminal");
  fs.writeFileSync(metadata, JSON.stringify({
    id, label, workspace, cwd: workspace, task: "", status: "ended", lifecycle: "dead",
    lifecyclePhase: "ended", terminalOutcome: "ended", createdAt: now, lastActivity: now,
    metadataSource: "process", metadataConfidence: 1,
  }), { flag: "wx", mode: 0o600 });
  fs.writeFileSync(replay, marker + "\n", { flag: "wx", mode: 0o600 });
  return { id, label, marker, metadata, replay };
}

async function checkRightsRecords(request, sessions) {
  const rows = await request("/sessions");
  assert.ok(Array.isArray(rows) && rows.length === sessions.length
    && sessions.every(({ id, label }) => rows.some(row => row.id === id && row.label === label)),
    "unexpected session metadata in the disposable workspace");
}

async function checkRightsReplay(request, session, erased = false) {
  const response = await request(`/sessions/${session.id}/terminal-output`);
  const lines = response?.lines;
  // Never include a mismatched response or synthetic payload in an assertion.
  assert.ok(Array.isArray(lines) && (erased ? lines.length === 0 : lines.length === 1 && lines[0] === session.marker),
    "unexpected session replay contents");
  return lines[0];
}

export async function exercisePackagedRights(profileRoot, workspace, reopen) {
  const data = rightsFixtureRoot(profileRoot, workspace);
  const target = seedEndedSession(data, workspace, "Rights target");
  const control = seedEndedSession(data, workspace, "Rights control");
  const started = performance.now();
  const request = await reopen();
  await checkRightsRecords(request, [target, control]);
  const copy = await checkRightsReplay(request, target);
  await checkRightsReplay(request, control);
  const recipient = new Map([[target.id, copy]]);
  await request(`/sessions/${target.id}/forget`, "DELETE");

  const restarted = await reopen();
  await checkRightsRecords(restarted, [control]);
  await checkRightsReplay(restarted, target, true);
  await checkRightsReplay(restarted, control);
  for (const path of [target.metadata, target.replay]) {
    assert.ok(!fs.lstatSync(path, { throwIfNoEntry: false }), "forgotten session file remains");
  }
  assert.ok(recipient.get(target.id) === target.marker, "recipient copy must survive local Forget");
  recipient.delete(target.id);
  assert.equal(recipient.size, 0, "simulated recipient did not complete the handoff");
  return {
    access: "passed", forgetAfterRestart: "passed", unrelatedSession: "preserved",
    simulatedRecipient: "erased-after-handoff", elapsedMs: Math.round(performance.now() - started),
  };
}

export async function runPackagedPrivacyQualification({
  appDir,
  platform = process.platform,
  arch = process.arch,
  buildId = process.env.GITHUB_SHA || "local-unreleased",
  allowWindowsProfile = false,
  outputJsonPath = null,
} = {}) {
  const packageJson = JSON.parse(fs.readFileSync(packageJsonPath, "utf8"));
  const resolvedAppDir = appDir
    ? resolve(appDir)
    : createReleaseArtifactExpectation(platform, arch, packageJson.version, resolve(import.meta.dirname, "..", "release")).appDir;
  const layout = resolvePackagedAppLayout(platform, resolvedAppDir);
  assertPackagedLayout(layout);

  const tempRoot = fs.mkdtempSync(join(tmpdir(), "orkworks-packaged-privacy-"));
  const userDataDir = join(tempRoot, "user-data");
  const workspaceDir = join(tempRoot, "workspace");
  fs.mkdirSync(userDataDir, { recursive: true });
  fs.mkdirSync(workspaceDir, { recursive: true });

  const profile = prepareSidecarProfileRoot({
    platform,
    tempRoot,
    allowWindowsProfile,
  });
  const privacyDir = join(profile.orkworksDir, "privacy");
  const openPlanToken = randomBytes(32).toString("hex");
  const rendererToken = randomBytes(32).toString("hex");
  const mockOllama = await startMockOllamaServer();
  let sidecar = null;

  try {
    // 1. Fresh install qualification: `.orkworks` does NOT exist beforehand.
    assert.equal(fs.existsSync(profile.orkworksDir), false, "fresh install profile must not pre-exist");
    const start = () => spawnPackagedSidecar(layout.sidecarBinary, {
      cwd: workspaceDir,
      env: { ...process.env, ...profile.extraEnv },
      openPlanToken,
      rendererToken,
    });

    sidecar = await start();
    const freshAuthority = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
      tokenHeader: "x-orkworks-open-plan-token",
      token: openPlanToken,
    });
    assert.equal(freshAuthority.status, 200, `fresh install GET /settings/privacy/authority failed: ${freshAuthority.text}`);
    assert.equal(freshAuthority.json.dispatchIntegration, "active");
    assert.equal(freshAuthority.json.state, "stored");
    assert.equal(freshAuthority.json.revision, null);
    assert.equal(freshAuthority.json.locallyDenied, false);
    assert.deepEqual(freshAuthority.json.grants, []);

    // Adopt disposable workspace on the live packaged sidecar using the same
    // namespaced canonical identity Electron main sends (`workspaceRestore.ts`).
    const canonicalWorkspace = fs.realpathSync.native(workspaceDir);
    const workspaceIdentity = toNamespacedPath(canonicalWorkspace);
    const adopted = await sidecarJson(sidecar.port, "/workspace", {
      method: "POST",
      tokenHeader: "x-orkworks-renderer-token",
      token: rendererToken,
      body: { path: canonicalWorkspace, workspaceIdentity },
    });
    assert.equal(adopted.status, 200, `POST /workspace failed: ${adopted.text}`);

    // Configure direct local Ollama Peon route via setup verification only.
    const savedProviders = await sidecarJson(sidecar.port, "/settings/providers", {
      method: "POST",
      tokenHeader: "x-orkworks-renderer-token",
      token: rendererToken,
      body: {
        version: 1,
        revision: 1,
        peonSelection: {
          provider: "ollama",
          model: "synthetic-model",
          ollamaBaseUrl: mockOllama.baseUrl,
        },
        ollamaBaseUrl: mockOllama.baseUrl,
        providers: [],
      },
    });
    assert.equal(savedProviders.status, 200, `POST /settings/providers failed: ${savedProviders.text}`);

    mockOllama.setAllowVerifyProbe(true);
    const verified = await sidecarJson(sidecar.port, "/settings/peon/provider/verify", {
      method: "POST",
      tokenHeader: "x-orkworks-renderer-token",
      token: rendererToken,
      body: {
        provider: "ollama",
        ollamaBaseUrl: mockOllama.baseUrl,
        generation: 1,
      },
    });
    assert.equal(verified.status, 200, `POST /settings/peon/provider/verify failed: ${verified.text}`);

    const applied = await sidecarJson(sidecar.port, "/settings/peon/test-and-apply", {
      method: "POST",
      tokenHeader: "x-orkworks-renderer-token",
      token: rendererToken,
      body: {
        selection: {
          provider: "ollama",
          model: "synthetic-model",
          ollamaBaseUrl: mockOllama.baseUrl,
        },
        generation: 1,
      },
    });
    mockOllama.setAllowVerifyProbe(false);
    assert.equal(applied.status, 200, `POST /settings/peon/test-and-apply failed: ${applied.text}`);

    // Configure Taskmaster Ollama selection so we can store an unrelated Taskmaster grant.
    const currentTm = await sidecarJson(sidecar.port, "/settings/taskmaster", {
      tokenHeader: "x-orkworks-open-plan-token",
      token: openPlanToken,
    });
    assert.equal(currentTm.status, 200, `GET /settings/taskmaster failed: ${currentTm.text}`);
    const nextTmSettings = {
      ...currentTm.json.settings,
      selection: {
        provider: "ollama",
        model: "synthetic-model",
        ollamaBaseUrl: mockOllama.baseUrl,
      },
      contextLevel: "workflow_context",
    };
    const updatedTm = await sidecarJson(sidecar.port, "/settings/taskmaster", {
      method: "POST",
      tokenHeader: "x-orkworks-open-plan-token",
      token: openPlanToken,
      body: nextTmSettings,
    });
    assert.equal(updatedTm.status, 200, `POST /settings/taskmaster failed: ${updatedTm.text}`);

    // Approve both Peon and Taskmaster Manual via real reviewed-disclosure flows.
    const { grant: tmGrant } = await approveTaskmasterManualViaHttp(sidecar.port, openPlanToken, mockOllama.baseUrl);
    await approvePeonViaHttp(sidecar.port, openPlanToken, mockOllama.baseUrl);

    let electronRuntime = null;
    for (const mode of ["invalid", "missing"]) {
      // Prepare stale backup + malformed/missing primary using packaged Electron binary.
      const prep = runPackagedElectronStage(layout, {
        stage: "prepare",
        mode,
        userDataDir,
        port: sidecar.port,
        openPlanToken,
        mockOllamaUrl: mockOllama.baseUrl,
        tempRoot,
      });
      electronRuntime = { electron: prep.electron, node: prep.node };

      // Stage 1: injected preference publication failure MUST still leave Peon durably revoked
      // while preserving the unrelated Taskmaster grant.
      runPackagedElectronStage(layout, {
        stage: "persist-failure",
        mode,
        userDataDir,
        port: sidecar.port,
        openPlanToken,
        mockOllamaUrl: mockOllama.baseUrl,
        tempRoot,
      });
      const afterFail = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
        tokenHeader: "x-orkworks-open-plan-token",
        token: openPlanToken,
      });
      assert.equal(afterFail.status, 200);
      assert.equal(afterFail.json.dispatchIntegration, "active");
      assert.equal(afterFail.json.grants.some((g) => g.purpose === "peon"), false, "Peon grant must be revoked before publication failure");
      const preservedTm = afterFail.json.grants.find((g) => g.purpose === "taskmaster_manual");
      assert.ok(preservedTm, "unrelated Taskmaster grant must be preserved");
      assert.deepEqual(preservedTm.grantRevision, tmGrant.grantRevision, "Taskmaster grant revision must remain exact");

      // Stage 2: recovery retry commits atomic settings publication and keeps Peon revoked.
      runPackagedElectronStage(layout, {
        stage: "commit",
        mode,
        userDataDir,
        port: sidecar.port,
        openPlanToken,
        mockOllamaUrl: mockOllama.baseUrl,
        tempRoot,
      });
      const afterCommit = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
        tokenHeader: "x-orkworks-open-plan-token",
        token: openPlanToken,
      });
      assert.equal(afterCommit.status, 200);
      assert.equal(afterCommit.json.grants.some((g) => g.purpose === "peon"), false);
      assert.deepEqual(
        afterCommit.json.grants.find((g) => g.purpose === "taskmaster_manual")?.grantRevision,
        tmGrant.grantRevision,
      );

      // Stage 3: re-approve Peon, then verify ordinary startup preserves the fresh grant without revoking.
      const { snapshot: reapproved } = await approvePeonViaHttp(sidecar.port, openPlanToken, mockOllama.baseUrl);
      runPackagedElectronStage(layout, {
        stage: "ordinary",
        mode,
        userDataDir,
        port: sidecar.port,
        openPlanToken,
        mockOllamaUrl: mockOllama.baseUrl,
        tempRoot,
      });
      const afterOrdinary = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
        tokenHeader: "x-orkworks-open-plan-token",
        token: openPlanToken,
      });
      assert.equal(afterOrdinary.status, 200);
      assert.deepEqual(afterOrdinary.json.revision, reapproved.revision, "ordinary startup must not advance authority revision");
      assert.equal(afterOrdinary.json.grants.some((g) => g.purpose === "peon"), true, "ordinary startup must preserve current Peon grant");
    }

    // Verify native local custody permissions & document hygiene while grants are stored.
    const custodyEvidence = verifyNativeCustodyPermissions(privacyDir, { platform });
    const documentEvidence = verifyAuthorityDocumentContent(privacyDir, [openPlanToken, rendererToken, "synthetic-secret"]);

    // Verify global revoke clears all grants cleanly and no unapproved model dispatch ever hit mock Ollama.
    const beforeRevokeAll = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
      tokenHeader: "x-orkworks-open-plan-token",
      token: openPlanToken,
    });
    const revokedAll = await sidecarJson(sidecar.port, "/settings/privacy/authority", {
      method: "POST",
      tokenHeader: "x-orkworks-open-plan-token",
      token: openPlanToken,
      body: { action: "revokeAll", expectedRevision: beforeRevokeAll.json.revision },
    });
    assert.equal(revokedAll.status, 200);
    assert.equal(revokedAll.json.dispatchIntegration, "active");
    assert.deepEqual(revokedAll.json.grants, []);
    assert.equal(mockOllama.stats().unexpectedGenerateCalls, 0, "zero unapproved model dispatches must occur");

    // After revocation, exercise the packaged session reader and Forget with no real tools.
    await sidecar.stop();
    sidecar = null;
    const rights = await exercisePackagedRights(profile.orkworksDir, canonicalWorkspace, async () => {
      if (sidecar) await sidecar.stop();
      sidecar = await start();
      const auth = { tokenHeader: "x-orkworks-renderer-token", token: rendererToken };
      const opened = await sidecarJson(sidecar.port, "/workspace", {
        ...auth, method: "POST", body: { path: canonicalWorkspace, workspaceIdentity },
      });
      assert.equal(opened.status, 200, "could not reopen the disposable workspace");
      const port = sidecar.port;
      return async (path, method = "GET") => {
        const result = await sidecarJson(port, path, { ...auth, method });
        assert.equal(result.status, 200, "packaged rights request failed");
        return result.json;
      };
    });
    assert.equal(mockOllama.stats().unexpectedGenerateCalls, 0, "no dispatch during the rights drill");

    const receipt = {
      schemaVersion: 1,
      status: "passed",
      qualifiedAt: new Date().toISOString(),
      platform,
      arch,
      appVersion: packageJson.version,
      buildId,
      dispatchIntegration: "active",
      appBinary: layout.appBinary,
      sidecarBinary: layout.sidecarBinary,
      electronRuntime,
      scenarios: {
        freshInstall: "passed",
        upgradeReplaceInvalidPrimary: "passed",
        upgradeCreateMissingPrimary: "passed",
        ordinaryStartupPreservesGrant: "passed",
        globalRevokeAll: "passed",
        rights,
      },
      custodyEvidence,
      documentEvidence,
      mockOllamaStats: mockOllama.stats(),
    };
    if (outputJsonPath) {
      fs.writeFileSync(outputJsonPath, `${JSON.stringify(receipt, null, 2)}\n`, "utf8");
    }
    return receipt;
  } finally {
    if (sidecar) await sidecar.stop();
    await mockOllama.close();
    if (profile.cleanupOrkworksDir) {
      fs.rmSync(profile.orkworksDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
    fs.rmSync(tempRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}

export function parseCliArgs(argv) {
  const options = {
    appDir: null,
    buildId: process.env.GITHUB_SHA || "local-unreleased",
    allowWindowsProfile: false,
    outputJsonPath: null,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--") {
      continue;
    } else if (arg === "--app-dir") {
      options.appDir = argv[++i] ?? null;
    } else if (arg === "--build-id") {
      options.buildId = argv[++i] ?? options.buildId;
    } else if (arg === "--output-json") {
      options.outputJsonPath = argv[++i] ?? null;
    } else if (arg === "--allow-windows-profile") {
      options.allowWindowsProfile = true;
    } else {
      throw new Error(`Unsupported argument: ${arg}`);
    }
  }
  return options;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const options = parseCliArgs(process.argv.slice(2));
  const receipt = await runPackagedPrivacyQualification(options);
  console.log(JSON.stringify(receipt, null, 2));
}
