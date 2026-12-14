import assert from "node:assert/strict";

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.setPath("userData", process.env.ORKWORKS_SESSION_READ_PROFILE);
  app.disableHardwareAcceleration();
  const progress = stage => console.error("[shell-fixture]", JSON.stringify({ scenario: "paged-session-reads", stage }));
  progress("waiting for app ready");
  app.whenReady().then(async () => {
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
    app.exit(0);
  }).catch(error => {
    console.error(error);
    app.exit(1);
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
  const { assertShellSubprocess, runShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");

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
      assertShellSubprocess(result);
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
}
