import assert from "node:assert/strict";
import { assertPagedSubprocess, trackPagedExit } from "./fixtures/pagedElectronLifecycle.mjs";

if (process.versions.electron) {
  const { app, BrowserWindow, ipcMain } = await import("electron");
  app.setPath("userData", process.env.ORKWORKS_SESSION_READ_PROFILE);
  app.disableHardwareAcceleration();
  const mode = process.env.ORKWORKS_SESSION_READ_MODE || "basic";
  const progress = stage => console.error("[shell-fixture]", JSON.stringify({ scenario: `paged-session-reads-${mode}`, stage }));
  const exit = trackPagedExit(app, progress);
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    if (mode === "fenced-ipc") {
      const { installPagedSessionReadIpc } = await import("../electron/pagedSessionReadIpc.ts");
      const portA = Number(process.env.ORKWORKS_SESSION_READ_PORT_A);
      const portB = Number(process.env.ORKWORKS_SESSION_READ_PORT_B);
      let generation = 0;
      let window = null;
      const owner = installPagedSessionReadIpc({
        ipc: ipcMain,
        runtime: { getGeneration: () => generation },
        getWindow: () => window,
        isProtocolEnabled: () => true,
      });
      const ws = (workspaceIdentity) => ({
        path: workspaceIdentity,
        workspaceIdentity,
        repo_root: workspaceIdentity,
        branch: "main",
        dirty: false,
        lastActiveSessionId: null,
        activeHarnessIds: ["codex"],
        activeHarnessRevision: 1,
        sessionReadProtocol: 2,
      });
      ipcMain.handle("fixture:close-a", () => {
        owner.onLifecycleChange({ state: "closing" });
        return true;
      });
      ipcMain.handle("fixture:burst-a-and-open-b", async () => {
        // Trigger Server A to write buffered WebSocket frames into the still-open server socket
        // after the renderer confirmed the closing fence, then pause briefly for loopback delivery
        // before opening Workspace B.
        const burstResponse = await fetch(`http://127.0.0.1:${portA}/trigger-buffered-burst`, { method: "POST" });
        assert.equal(burstResponse.status, 200, "Server A must confirm buffered burst was written");
        await new Promise(resolve => setTimeout(resolve, 25));
        generation = 2;
        owner.onLifecycleChange({ state: "ready", port: portB, workspace: ws("/fixture-b"), historyDiagnostic: null });
        return owner.getCurrentBinding();
      });
      progress("creating fenced window");
      window = new BrowserWindow({
        show: false,
        webPreferences: {
          partition: "session-read-fenced-fixture",
          preload: process.env.ORKWORKS_SESSION_READ_PRELOAD,
          sandbox: true,
          contextIsolation: true,
          nodeIntegration: false,
        },
      });
      // Establish Workspace A BEFORE loading the page so the renderer exercises initial
      // getBinding() hydration across the sandboxed preload bridge.
      generation = 1;
      owner.onLifecycleChange({ state: "ready", port: portA, workspace: ws("/fixture-a"), historyDiagnostic: null });
      progress("loading fenced fixture");
      await window.loadURL(process.env.ORKWORKS_SESSION_READ_FIXTURE);
      progress("evaluate: fenced transport result");
      const result = await window.webContents.executeJavaScript("window.fencedSessionReadResult");
      assert.equal(result.hydratedInitialBinding, true, "preload must hydrate an already-ready workspace via getBinding()");
      assert.equal(result.leakedBufferedA, false, "buffered Workspace A frames must not cross the Electron fence");
      assert.equal(result.distinctFences, true, "workspace switch must mint a new fenceToken");
      assert.deepEqual(result.workspaceAEvents, [
        { source: "stream", live: ["a-initial"], generation: "9007199254740993" },
      ]);
      assert.deepEqual(result.workspaceBEvents, [
        { source: "stream", live: ["b-initial"], generation: "9007199254740993" },
        { source: "unavailable" },
        { source: "rest", live: ["b-fallback-live"], history: ["b-closed"] },
        { source: "stream", live: ["b-reconnected"], generation: "9007199254740994" },
        { source: "stream", live: ["b-reconnected", "b-delta"] },
      ]);
      exit(0);
      return;
    }
    progress("creating window");
    const window = new BrowserWindow({ show: false, webPreferences: { partition: "session-read-fixture" } });
    progress("loading fixture");
    await window.loadURL(process.env.ORKWORKS_SESSION_READ_FIXTURE);
    progress("evaluate: transport result");
    const result = await window.webContents.executeJavaScript("window.sessionReadResult");
    assert.deepEqual(result, {
      sources: ["stream", "unavailable", "rest"],
      snapshot: { live: ["first-live"], generation: "9007199254740993" },
      live: ["fallback-live"],
      history: ["closed"],
    });
    exit(0);
  }).catch(error => {
    console.error(error);
    exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  const { createHash } = await import("node:crypto");
  const { once } = await import("node:events");
  const { mkdtemp, rm } = await import("node:fs/promises");
  const { createServer } = await import("node:http");
  const { createRequire } = await import("node:module");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const { fileURLToPath } = await import("node:url");
  const { build } = await import("esbuild");
  const { runShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");

  const token = "fixture-renderer";
  const generation = "9007199254740993";
  const row = (id, state) => ({
    id, createdAt: "2026-01-01T00:00:00Z", revision: "1", organizationRevision: "0",
    state, recency: 1767225600000000, title: id, summary: null, repository: null,
    branch: null, harness: "codex", model: "fixture", nativeId: null, previewTruncated: false,
    ...(state === "active" ? { lifecyclePhase: "active" } : {}),
  });

  // Only the fixture's unmasked text frames are sent. Chromium owns the client handshake.
  function frame(value) {
    const bytes = Buffer.from(JSON.stringify(value));
    assert.ok(bytes.length > 125 && bytes.length < 65_536);
    const header = Buffer.from([0x81, 126, bytes.length >> 8, bytes.length & 255]);
    return Buffer.concat([header, bytes]);
  }

  test("Electron negotiates session reads and authenticates bounded REST recovery", async () => {
    const root = fileURLToPath(new URL("../", import.meta.url));
    const directory = await mkdtemp(join(tmpdir(), "orkworks-session-read-electron-"));
    const sockets = new Set();
    const requests = [];
    const upgrades = [];
    let server;
    try {
      const bundle = await build({
        stdin: {
          resolveDir: root,
          contents: `
            import { startPagedSessionReads } from "./src/pagedSessionReads.ts";
            window.orkworks = { getBackendToken: () => ${JSON.stringify(token)} };
            window.sessionReadResult = new Promise((resolve, reject) => {
              const sources = [];
              let snapshot;
              const reader = startPagedSessionReads({
                binding: { backendUrl: location.origin, workspaceIdentity: "/fixture", sessionReadProtocol: 2 },
                onEvent(event) {
                  sources.push(event.source);
                  if (event.source === "stream") snapshot = {
                    live: event.live.map(row => row.id), generation: event.historyGeneration,
                  };
                  if (event.source === "rest") {
                    reader.dispose();
                    resolve({ sources, snapshot, live: event.live.map(row => row.id), history: event.history.rows.map(row => row.id) });
                  }
                },
              });
              if (!reader) reject(new Error("Version-2 fixture was not admitted"));
            });
          `,
        },
        bundle: true,
        write: false,
        platform: "browser",
      });
      server = createServer((request, response) => {
        switch (request.url) {
          case "/":
            response.setHeader("Content-Type", "text/html");
            response.end('<!doctype html><script src="/fixture.js"></script>');
            break;
          case "/fixture.js":
            response.setHeader("Content-Type", "text/javascript");
            response.end(bundle.outputFiles[0].text);
            break;
          case "/sessions/live":
          case "/sessions/history?limit=50":
            requests.push({ url: request.url, credential: request.headers["x-orkworks-renderer-token"] });
            response.setHeader("Content-Type", "application/json");
            response.end(JSON.stringify(request.url === "/sessions/live"
              ? { rows: [row("fallback-live", "active")] }
              : { rows: [row("closed", "closed")], generation, cursor: null, hasMore: false }));
            break;
          default:
            response.writeHead(404).end();
        }
      });
      server.on("upgrade", (request, socket) => {
        sockets.add(socket);
        socket.once("close", () => sockets.delete(socket));
        socket.on("error", () => socket.destroy());
        upgrades.push({ url: request.url, protocols: request.headers["sec-websocket-protocol"] });
        const accept = createHash("sha1").update(request.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest("base64");
        const headers = [
          "HTTP/1.1 101 Switching Protocols", "Upgrade: websocket", "Connection: Upgrade",
          "Sec-WebSocket-Protocol: orkworks.v1", "Sec-WebSocket-Accept: " + accept, "", "",
        ].join("\r\n");
        const base = { version: 2, instance: "fixture-instance", history_changed: generation };
        socket.write(Buffer.concat([
          Buffer.from(headers),
          frame({ ...base, reset: true, sequence: 0, changed: [row("first-live", "active")], removed: [] }),
          frame({ ...base, reset: false, base: 1, sequence: 2, changed: [row("after-gap", "active")], removed: [] }),
        ]));
        socket.once("data", () => socket.end());
      });
      server.listen(0, "127.0.0.1");
      await once(server, "listening");
      const require = createRequire(import.meta.url);
      const electron = require("electron");
      const linux = process.platform === "linux";
      const headless = linux && !process.env.DISPLAY;
      const launch = [...(linux ? ["--no-sandbox"] : []), fileURLToPath(import.meta.url)];
      const env = {
        ...process.env,
        ORKWORKS_SESSION_READ_PROFILE: join(directory, "profile"),
        ORKWORKS_SESSION_READ_FIXTURE: `http://127.0.0.1:${server.address().port}/`,
      };
      delete env.ELECTRON_RUN_AS_NODE;
      const result = await runShellSubprocess(headless ? "xvfb-run" : electron,
        headless ? ["-a", electron, ...launch] : launch, { env, logDir: directory, timeout: 30_000 });
      assertPagedSubprocess(result);
      assert.deepEqual(upgrades[0], {
        url: "/workspace/updates?workspace=%2Ffixture&sessionReadProtocol=2",
        protocols: `orkworks.v1, orkworks.token.${token}`,
      });
      assert.deepEqual(requests, [
        { url: "/sessions/live", credential: token },
        { url: "/sessions/history?limit=50", credential: token },
      ]);
    } finally {
      for (const socket of sockets) socket.destroy();
      if (server) await new Promise(resolve => server.close(resolve));
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });

  test("Electron IPC fences network-buffered workspace-switch frames and recovers on negotiated reconnect", async () => {
    const { writeFile } = await import("node:fs/promises");
    const root = fileURLToPath(new URL("../", import.meta.url));
    const directory = await mkdtemp(join(tmpdir(), "orkworks-session-read-fenced-"));
    const sockets = new Set();
    const upgradesA = [];
    const upgradesB = [];
    const requestsA = [];
    const requestsB = [];
    let socketA = null;
    let burstWritten = false;
    let serverA;
    let serverB;
    try {
      const preloadPath = join(directory, "preload.cjs");
      const preloadBundle = await build({
        stdin: {
          resolveDir: root,
          contents: `
            import { contextBridge, ipcRenderer } from "electron";
            import {
              canonicalizePagedSessionReadBinding,
              PAGED_SESSION_READ_FENCE_CHANNEL,
              PAGED_SESSION_READ_GET_BINDING_CHANNEL,
              subscribePagedSessionReadFence,
            } from "./electron/pagedSessionReadIpc.ts";
            contextBridge.exposeInMainWorld("orkworks", {
              getBackendToken: () => ${JSON.stringify(token)},
              pagedSessionRead: {
                getBinding: () => ipcRenderer.invoke(PAGED_SESSION_READ_GET_BINDING_CHANNEL).then(canonicalizePagedSessionReadBinding),
                onFenceEvent: (callback) => subscribePagedSessionReadFence(
                  (listener) => {
                    const handler = (_event, data) => listener(data);
                    ipcRenderer.on(PAGED_SESSION_READ_FENCE_CHANNEL, handler);
                    return () => ipcRenderer.removeListener(PAGED_SESSION_READ_FENCE_CHANNEL, handler);
                  },
                  () => ipcRenderer.invoke(PAGED_SESSION_READ_GET_BINDING_CHANNEL),
                  callback,
                ),
              },
              closeA: () => ipcRenderer.invoke("fixture:close-a"),
              burstAAndOpenB: () => ipcRenderer.invoke("fixture:burst-a-and-open-b"),
            });
          `,
        },
        bundle: true,
        write: false,
        format: "cjs",
        platform: "node",
        external: ["electron"],
      });
      await writeFile(preloadPath, preloadBundle.outputFiles[0].text, "utf8");

      const rendererBundle = await build({
        stdin: {
          resolveDir: root,
          contents: `
            import { createFencedPagedSessionReader } from "./src/pagedSessionReads.ts";
            window.fencedSessionReadResult = new Promise((resolve, reject) => {
              const workspaceAEvents = [];
              const workspaceBEvents = [];
              const seenFenceTokens = new Set();
              let hydratedInitialBinding = false;
              let leakedBufferedA = false;
              let closeRequested = false;
              let burstTriggered = false;
              const summarize = (event) => {
                if (event.source === "stream") {
                  return {
                    source: "stream",
                    ...(event.live ? { live: event.live.map(r => r.id) } : {}),
                    ...(event.historyGeneration ? { generation: event.historyGeneration } : {}),
                  };
                }
                if (event.source === "rest") {
                  return {
                    source: "rest",
                    live: event.live.map(r => r.id),
                    history: event.history ? event.history.rows.map(r => r.id) : [],
                  };
                }
                return { source: "unavailable" };
              };
              const reader = createFencedPagedSessionReader({
                bridge: window.orkworks.pagedSessionRead,
                onBindingChange(binding, reason) {
                  if (binding) {
                    if (seenFenceTokens.size === 0 && binding.workspaceIdentity === "/fixture-a") {
                      hydratedInitialBinding = true;
                    }
                    seenFenceTokens.add(binding.fenceToken);
                  } else if (closeRequested && !burstTriggered && reason === "workspace-closing") {
                    burstTriggered = true;
                    void window.orkworks.burstAAndOpenB().catch(reject);
                  }
                },
                onEvent(event, binding) {
                  if (event.source === "stream" && event.live?.some(r => r.id.startsWith("a-buffered-"))) {
                    leakedBufferedA = true;
                  }
                  if (binding.workspaceIdentity === "/fixture-a") {
                    workspaceAEvents.push(summarize(event));
                    if (!closeRequested && event.source === "stream") {
                      closeRequested = true;
                      void window.orkworks.closeA().catch(reject);
                    }
                    return;
                  }
                  if (binding.workspaceIdentity === "/fixture-b") {
                    workspaceBEvents.push(summarize(event));
                    if (event.source === "stream" && event.live?.some(r => r.id === "b-delta")) {
                      reader.dispose();
                      resolve({
                        hydratedInitialBinding,
                        leakedBufferedA,
                        distinctFences: seenFenceTokens.size === 2,
                        workspaceAEvents,
                        workspaceBEvents,
                      });
                    }
                  }
                },
              });
            });
          `,
        },
        bundle: true,
        write: false,
        platform: "browser",
      });

      const upgradeSocket = (request, socket, onConnected) => {
        sockets.add(socket);
        socket.once("close", () => sockets.delete(socket));
        socket.on("error", () => socket.destroy());
        const accept = createHash("sha1")
          .update(request.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
          .digest("base64");
        const headers = [
          "HTTP/1.1 101 Switching Protocols", "Upgrade: websocket", "Connection: Upgrade",
          "Sec-WebSocket-Protocol: orkworks.v1", "Sec-WebSocket-Accept: " + accept, "", "",
        ].join("\r\n");
        onConnected(Buffer.from(headers));
      };

      serverA = createServer((request, response) => {
        if (request.url === "/") {
          response.setHeader("Content-Type", "text/html");
          response.end('<!doctype html><script src="/fixture.js"></script>');
          return;
        }
        if (request.url === "/fixture.js") {
          response.setHeader("Content-Type", "text/javascript");
          response.end(rendererBundle.outputFiles[0].text);
          return;
        }
        if (request.url === "/trigger-buffered-burst" && request.method === "POST") {
          if (!socketA || socketA.destroyed || !socketA.writable) {
            response.writeHead(500).end("socketA unavailable");
            return;
          }
          const baseA = { version: 2, instance: "inst-a" };
          socketA.write(Buffer.concat([
            frame({ ...baseA, reset: false, base: 0, sequence: 1, changed: [row("a-buffered-1", "active")], removed: [] }),
            frame({ ...baseA, reset: false, base: 1, sequence: 2, changed: [row("a-buffered-2", "active")], removed: [] }),
            frame({ ...baseA, reset: false, base: 2, sequence: 3, changed: [row("a-buffered-3", "active")], removed: [] }),
          ]));
          burstWritten = true;
          response.writeHead(200).end("ok");
          return;
        }
        requestsA.push({ url: request.url, credential: request.headers["x-orkworks-renderer-token"] });
        response.writeHead(404).end();
      });
      serverA.on("upgrade", (request, socket) => {
        upgradesA.push({ url: request.url, protocols: request.headers["sec-websocket-protocol"] });
        socketA = socket;
        upgradeSocket(request, socket, (headers) => {
          const baseA = { version: 2, instance: "inst-a", history_changed: generation };
          socket.write(Buffer.concat([
            headers,
            frame({ ...baseA, reset: true, sequence: 0, changed: [row("a-initial", "active")], removed: [] }),
          ]));
        });
      });

      let bSocketCount = 0;
      serverB = createServer((request, response) => {
        response.setHeader("Access-Control-Allow-Origin", "*");
        response.setHeader("Access-Control-Allow-Headers", "x-orkworks-renderer-token, x-orkworks-session-read-protocol");
        if (request.method === "OPTIONS") {
          response.writeHead(204).end();
          return;
        }
        if (request.url === "/sessions/live" || request.url === "/sessions/history?limit=50") {
          requestsB.push({ url: request.url, credential: request.headers["x-orkworks-renderer-token"] });
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify(request.url === "/sessions/live"
            ? { rows: [row("b-fallback-live", "active")] }
            : { rows: [row("b-closed", "closed")], generation, cursor: null, hasMore: false }));
          return;
        }
        response.writeHead(404).end();
      });
      serverB.on("upgrade", (request, socket) => {
        upgradesB.push({ url: request.url, protocols: request.headers["sec-websocket-protocol"] });
        const attempt = ++bSocketCount;
        upgradeSocket(request, socket, (headers) => {
          if (attempt === 1) {
            const baseB1 = { version: 2, instance: "inst-b-1", history_changed: generation };
            socket.write(Buffer.concat([
              headers,
              frame({ ...baseB1, reset: true, sequence: 0, changed: [row("b-initial", "active")], removed: [] }),
              frame({ version: 2, instance: "inst-b-1", reset: false, base: 4, sequence: 5, changed: [row("b-gap", "active")], removed: [] }),
            ]));
            socket.once("data", () => socket.end());
          } else {
            const nextGen = "9007199254740994";
            const baseB2 = { version: 2, instance: "inst-b-2" };
            socket.write(Buffer.concat([
              headers,
              frame({ ...baseB2, reset: true, sequence: 0, changed: [row("b-reconnected", "active")], removed: [], history_changed: nextGen }),
              frame({ ...baseB2, reset: false, base: 0, sequence: 1, changed: [row("b-delta", "active")], removed: [] }),
            ]));
          }
        });
      });

      serverA.listen(0, "127.0.0.1");
      serverB.listen(0, "127.0.0.1");
      await Promise.all([once(serverA, "listening"), once(serverB, "listening")]);
      const portA = serverA.address().port;
      const portB = serverB.address().port;

      const require = createRequire(import.meta.url);
      const electron = require("electron");
      const linux = process.platform === "linux";
      const headless = linux && !process.env.DISPLAY;
      const launch = [...(linux ? ["--no-sandbox"] : []), fileURLToPath(import.meta.url)];
      const env = {
        ...process.env,
        ORKWORKS_SESSION_READ_MODE: "fenced-ipc",
        ORKWORKS_SESSION_READ_PROFILE: join(directory, "profile"),
        ORKWORKS_SESSION_READ_FIXTURE: `http://127.0.0.1:${portA}/`,
        ORKWORKS_SESSION_READ_PRELOAD: preloadPath,
        ORKWORKS_SESSION_READ_PORT_A: String(portA),
        ORKWORKS_SESSION_READ_PORT_B: String(portB),
      };
      delete env.ELECTRON_RUN_AS_NODE;
      const result = await runShellSubprocess(headless ? "xvfb-run" : electron,
        headless ? ["-a", electron, ...launch] : launch, { env, logDir: directory, timeout: 30_000 });
      assertPagedSubprocess(result);

      assert.equal(burstWritten, true, "Server A must write buffered trailing frames into socketA");
      assert.deepEqual(upgradesA, [{
        url: "/workspace/updates?workspace=%2Ffixture-a&sessionReadProtocol=2",
        protocols: `orkworks.v1, orkworks.token.${token}`,
      }]);
      assert.equal(requestsA.length, 0);
      assert.deepEqual(upgradesB, [
        {
          url: "/workspace/updates?workspace=%2Ffixture-b&sessionReadProtocol=2",
          protocols: `orkworks.v1, orkworks.token.${token}`,
        },
        {
          url: "/workspace/updates?workspace=%2Ffixture-b&sessionReadProtocol=2",
          protocols: `orkworks.v1, orkworks.token.${token}`,
        },
      ]);
      assert.deepEqual(requestsB, [
        { url: "/sessions/live", credential: token },
        { url: "/sessions/history?limit=50", credential: token },
      ]);
    } finally {
      for (const socket of sockets) socket.destroy();
      if (serverA) await new Promise(resolve => serverA.close(resolve));
      if (serverB) await new Promise(resolve => serverB.close(resolve));
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
