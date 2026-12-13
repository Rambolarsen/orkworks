// This entrypoint is copied only into the disposable qualification bundle.
const configuredRoot = process.env.ORKWORKS_PEON_SAVE_ROOT;
const scenario = process.env.ORKWORKS_PEON_SAVE_CASE;
if (!configuredRoot || !scenario) process.exit(1);

const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const { basename, dirname, join } = require("node:path");
const { Transform } = require("node:stream");
const { pathToFileURL } = require("node:url");
const { app, BrowserWindow, dialog, ipcMain } = require("electron");
const { installPeonCaptureIpc } = require("./peonCaptureIpc.js");
const { choosePeonCaptureSavePath } = require("./peonCaptureSaveDialog.js");
const { preparePrivateCaptureExport } = require("./privateCaptureExport.js");

const outcomes = {
  cancel: ["cancelled", true],
  refused: ["destinationUnavailable", true],
  saved: ["saved", false],
  workspace: ["captureUnavailable", false],
  unknown: ["unknown", false],
  restart: ["restart", false],
  custody: ["discarded", false],
  "custody-restart": ["restart", false],
};
const custodyRun = scenario === "custody" || scenario === "custody-restart";
assert(Object.hasOwn(outcomes, scenario) || ["document", "window", "exit"].includes(scenario));
assert(process.platform === "darwin" && app.isPackaged);
assert.equal(basename(process.execPath), "Peon Save Qualification");
assert.equal(app.getName(), "Peon Save Qualification");
const root = fs.realpathSync(configuredRoot);
assert.match(root, /^\/private\/tmp\/orkworks-native-save\.[a-zA-Z0-9]+\/runs$/);
assert.equal(fs.statSync(root).mode & 0o777, 0o700);
const profile = join(root, "profile");
const caseDir = join(root, scenario);
const destination = join(caseDir, "destination");
const targetFile = join(destination, "capture.json");
fs.mkdirSync(profile, { recursive: true, mode: 0o700 });
assert.equal(fs.realpathSync(profile), profile);
assert.equal(fs.statSync(profile).mode & 0o777, 0o700);
fs.mkdirSync(caseDir, { mode: 0o700 });
fs.mkdirSync(destination, { mode: 0o700 });
if (scenario === "refused") fs.chmodSync(destination, 0o755);
app.setPath("userData", profile);
app.setPath("sessionData", profile);
if (custodyRun) app.setAppLogsPath(join(caseDir, "logs"));
app.commandLine.appendSwitch("disable-background-networking");
app.on("window-all-closed", () => {});

const packet = '{ "payload": {"preparedRows":["synthetic native Save ☃"]} }\n';
const captureId = "4274afff-869d-4893-8d44-d37fd6277375";
const target = { workspaceIdentity: "/synthetic-workspace", sessionId: "synthetic-session", createdAt: "2026-12-12T00:00:00Z" };
const live = { id: target.sessionId, created_at: target.createdAt, label: "Synthetic session", lifecycle: "alive", lifecyclePhase: "active", sessionState: "active" };
const rendererPath = join(__dirname, "peonSaveQualification.html");
const documentUrl = pathToFileURL(rendererPath);
if (scenario === "restart" || scenario === "custody-restart") documentUrl.searchParams.set("mode", "restart");
if (scenario === "custody") documentUrl.searchParams.set("mode", "custody");
const receiptFile = join(caseDir, "receipt.ndjson");
let generation = 1;
let state = "idle";
let consumed = 0;
let commits = 0;
let workerClosed;
let finishing = false;
const events = new Map();
let selectionsChecked = 0;

function record(event, details = {}) {
  events.set(event, (events.get(event) ?? 0) + 1);
  fs.appendFileSync(receiptFile, JSON.stringify({ event, ...details }) + "\n", { mode: 0o600 });
}

function fail() {
  record("assertion-failed");
  app.exit(1);
}

async function finish(result, previewAvailable = false) {
  if (finishing) return;
  finishing = true;
  const workerResult = await workerClosed;
  try {
    assert.equal(selectionsChecked, 1);
    if (scenario === "workspace") {
      assert.equal(events.get("ready-empty-stage"), 1);
      assert.equal(events.get("workspace-invalidated"), 1);
    }
    if (scenario === "unknown") {
      assert.equal(events.get("success-receipt-dropped"), 1);
      assert.deepEqual(workerResult, { code: 0, signal: null });
    }
    if (custodyRun) {
      assert.equal(events.has("native-sheet"), false);
      assert.equal(workerClosed, undefined);
      assert.equal(events.get("preview-returned") ?? 0, scenario === "custody" ? 1 : 0);
      assert.equal(events.get("capture-revoked") ?? 0, scenario === "custody" ? 1 : 0);
    }
    const fileExpected = result === "saved" || result === "unknown";
    assert.equal(commits, fileExpected ? 1 : 0);
    assert.equal(consumed, ["cancelled", "destinationUnavailable", "discarded", "restart"].includes(result) ? 0 : 1);
    assert.deepEqual(fs.readdirSync(destination), fileExpected ? ["capture.json"] : []);
    if (fileExpected) {
      assert(fs.readFileSync(targetFile).equals(Buffer.from(packet)));
      assert.equal(fs.statSync(targetFile).mode & 0o7777, 0o600);
    }
    record("verified", { result, previewAvailable, consumed, commits, selectionsChecked });
    app.quit();
  } catch {
    fail();
  }
}

function syntheticSend(port, resource, options) {
  assert.equal(port, 4123);
  assert.equal(options.token, "synthetic-token");
  assert(!options.signal.aborted);
  if (resource === "sessions") return Response.json([live]);
  assert.equal(resource, "sessions/synthetic-session/peon-evaluation-capture");
  const { action, captureId: id } = options.jsonBody;
  if (action !== "reserve") assert.equal(id, captureId);
  const receipt = state => Response.json({ state, captureId, reason: null });
  switch (action) {
    case "reserve":
      assert.equal(state, "idle");
      state = "reserved";
      return receipt("reserved");
    case "arm":
      assert.equal(state, "reserved");
      state = "ready";
      return receipt("armed");
    case "renew":
      assert.equal(state, "ready");
      return new Response(null, { status: 204 });
    case "preview":
      assert.equal(state, "ready");
      if (custodyRun) record("preview-returned");
      return new Response(packet, { headers: { "content-type": "application/json" } });
    case "consumeForExport":
      assert.equal(state, "ready");
      state = "consumed";
      consumed++;
      record("consumed");
      return new Response(packet, { headers: { "content-type": "application/json" } });
    case "revoke":
      state = "revoked";
      if (custodyRun) record("capture-revoked");
      return new Response(null, { status: 204 });
    default:
      throw new Error("Unexpected fixture request");
  }
}

function launchWorker(binary, args, options) {
  const child = spawn(binary, args, options);
  workerClosed = new Promise(resolve => child.once("close", (code, signal) => {
    record("worker-closed", { code, signal });
    resolve({ code, signal });
  }));
  if (scenario === "unknown") {
    // Let the actual worker publish and exit normally. Drop its success byte
    // at the fixture's transport boundary so the real client receives no ACK.
    child.stdout = child.stdout.pipe(new Transform({
      transform(chunk, _encoding, next) {
        if (chunk.length === 1 && chunk[0] === 0x53) {
          record("success-receipt-dropped");
          next();
        } else {
          next(null, chunk);
        }
      },
    }));
  }
  return child;
}

app.whenReady().then(async () => {
  const context = {
    port: 4123, token: "synthetic-token", generation,
    workspaceIdentity: target.workspaceIdentity,
    signal: new AbortController().signal,
  };
  const window = new BrowserWindow({
    show: !custodyRun,
    width: 660, height: 340,
    webPreferences: { preload: join(__dirname, "preload.js"), sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  window.webContents.session.webRequest.onBeforeRequest(
    { urls: ["http://*/*", "https://*/*"] },
    (_request, callback) => callback({ cancel: true }),
  );
  window.webContents.setWindowOpenHandler(() => ({ action: "deny" }));

  const owner = installPeonCaptureIpc({
    ipc: ipcMain,
    runtime: {
      getReadyNavigationIdentity: () => {
        selectionsChecked++;
        return { workspaceIdentity: target.workspaceIdentity, generation, isCurrent: () => generation === 1 };
      },
      runReady: async operation => operation(context),
    },
    getWindow: () => window,
    documentUrl: () => documentUrl.href,
    qualified: () => true,
    debugEnabled: () => true,
    confirm: async () => true,
    send: async (...args) => syntheticSend(...args),
    chooseSavePath: async parent => {
      record("native-sheet");
      const path = await choosePeonCaptureSavePath(parent, {
        showSaveDialog: (owner, options) => dialog.showSaveDialog(owner, { ...options, defaultPath: targetFile }),
      });
      if (path === null) {
        record("dialog-cancelled");
        return null;
      }
      // Finder can resolve a path alias. Refuse every destination except
      // the exact synthetic filename under this run's owned directory.
      assert.equal(fs.realpathSync(dirname(path)), destination);
      assert.equal(basename(path), basename(targetFile));
      record("dialog-confirmed");
      return targetFile;
    },
    prepareExport: async (path, signal) => {
      assert.equal(path, targetFile);
      const helper = await preparePrivateCaptureExport(join(process.resourcesPath, "orkworksd"), path, signal, { launch: launchWorker });
      return {
        ...helper,
        async stage(text) {
          assert.equal(text, packet);
          await helper.stage(text);
          const entries = fs.readdirSync(destination);
          assert.equal(entries.length, 1);
          assert.match(entries[0], /^\.orkworks-capture-.+\.tmp$/);
          assert.equal(fs.statSync(join(destination, entries[0])).size, 0);
          record("ready-empty-stage");
          if (scenario === "exit") process.kill(process.pid, "SIGKILL");
          if (scenario === "workspace") {
            generation++;
            owner.invalidate();
            record("workspace-invalidated");
          }
          if (scenario === "document") {
            await window.loadFile(rendererPath, { query: { mode: "replaced" } });
            record("document-replaced");
            void finish("document");
          }
          if (scenario === "window") {
            window.destroy();
            record("window-destroyed");
            void finish("window");
          }
        },
        commit() {
          commits++;
          record("commit");
          return helper.commit();
        },
      };
    },
  });
  window.on("closed", () => owner.invalidate());
  window.webContents.on("did-start-navigation", (_event, _url, _inPlace, isMainFrame) => {
    if (isMainFrame) owner.invalidate();
  });
  window.webContents.on("console-message", ({ message }) => {
    if (!message.startsWith("PEON_SAVE_QUALIFICATION ")) return;
    try {
      const receipt = JSON.parse(message.slice("PEON_SAVE_QUALIFICATION ".length));
      assert.deepEqual([receipt.result, receipt.previewAvailable], outcomes[scenario]);
      void finish(receipt.result, receipt.previewAvailable);
    } catch {
      fail();
    }
  });
  await window.loadURL(documentUrl.href);
  record("window-loaded");
}).catch(fail);

setTimeout(fail, 120_000).unref();
