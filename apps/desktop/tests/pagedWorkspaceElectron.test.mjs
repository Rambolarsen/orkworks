// The whole app in Electron with a stand-in sidecar: a workspace that keeps its
// sessions in SQLite is opened, browsed and changed, next to a JSON one.
import assert from "node:assert/strict";
import { assertPagedSubprocess, trackPagedExit } from "./fixtures/pagedElectronLifecycle.mjs";
import { javascriptLiteral } from "./helpers/javascriptLiteral.mjs";

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  const { writeFileSync } = await import("node:fs");
  const { join } = await import("node:path");
  app.setPath("userData", process.env.ORKWORKS_PAGED_UI_PROFILE);
  app.disableHardwareAcceleration();
  const progress = stage => console.error("[shell-fixture]", JSON.stringify({ scenario: "paged-workspace", stage }));
  const exit = trackPagedExit(app, progress);
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const window = new BrowserWindow({
      show: false, width: 1280, height: 800, webPreferences: { partition: "paged-workspace-fixture" },
    });
    window.webContents.on("console-message", event => {
      if (event.level === "error" || event.level === "warning") console.error("[renderer]", event.message);
    });
    const capture = async label => {
      const directory = process.env.ORKWORKS_REPLAY_ARTIFACT_DIR;
      if (!directory) return;
      await run("await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))");
      writeFileSync(join(directory, `${label}.png`), (await window.webContents.capturePage()).toPNG());
    };
    const run = async source => window.webContents.executeJavaScript(`(async () => { ${source} })()`);
    const waitFor = async (condition, label) => {
      const deadline = Date.now() + 8_000;
      while (Date.now() < deadline) {
        if (await run(`return Boolean(${condition})`)) return;
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      throw new Error(`Timed out: ${label}\n${await run("return document.body.innerText")}`);
    };
    const click = async selector => {
      await waitFor(`document.querySelector(${javascriptLiteral(selector)}) && !document.querySelector(${javascriptLiteral(selector)}).disabled`, `clickable ${selector}`);
      await run(`document.querySelector(${javascriptLiteral(selector)}).click()`);
    };
    const id = name => `[data-testid="${name}"]`;
    const pageRow = session => `${id("paged-sessions-surface")} [data-session-id="${session}"]`;
    const liveRows = "[...document.querySelectorAll('#sessions-list [data-session-id]')].map(row => row.dataset.sessionId).join()";
    const requests = () => run("return (await fetch('/fixture/requests')).json()");

    progress("loading fixture");
    await window.loadURL(process.env.ORKWORKS_PAGED_UI_FIXTURE);
    try {
      progress("evaluate: JSON workspace");
      await waitFor(`${liveRows} === "json-live,json-past"`, "a JSON workspace lists every session");
      assert.equal(await run("return document.querySelector('.session-view-switch')"), null);

      progress("evaluate: SQLite workspace");
      await run("await openWorkspace('/sql')");
      await waitFor(`${liveRows} === "live-1"`, "a SQLite workspace lists running sessions");
      await waitFor("document.querySelectorAll('[data-storage-notice]').length === 3", "leftovers are shown");
      await capture("running");
      for (const left of [2, 1, 0]) {
        await click("[data-storage-notice] button");
        await waitFor(`document.querySelectorAll("[data-storage-notice]").length === ${left}`, "notices are dismissed one by one");
      }

      progress("evaluate: browse and search");
      await click(".session-view-switch button:last-child");
      await waitFor(`document.querySelector('${id("paged-list-scroller")}')?.dataset.loadedRows === "51"`, "first page");
      await click(id("paged-load-older"));
      await waitFor(`document.querySelector('${id("paged-list-scroller")}').dataset.loadedRows === "62"`, "second page");
      await run(`const input = document.querySelector('${id("paged-search-input")}');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, "needle");
        input.dispatchEvent(new Event("input", { bubbles: true }));`);
      await click(id("paged-search-submit"));
      await waitFor(`document.querySelector('${pageRow("past-55")}')`, "search finds a session that was not loaded");

      progress("evaluate: open a past session");
      await click(pageRow("past-55"));
      await waitFor(`document.querySelector('${id("paged-detail-ready")}[data-session-id="past-55"]')`, "recorded facts");
      await waitFor("document.querySelector('.shell-main')?.innerText.includes('Needle task')", "the main view shows the past session");
      await waitFor("document.querySelector('.shell-main .xterm-rows')?.textContent.includes('Output of Needle task')", "its recorded output");
      await capture("past-session");

      progress("evaluate: unreadable evidence");
      await click("[data-shell-command=details]");
      await waitFor("document.querySelector('#root').textContent.includes('Workflow observations are unavailable right now.')", "unreadable evidence is not an empty list");
      await capture("details");
      await click("[data-shell-command=details]");

      progress("evaluate: the open past session survives other changes");
      await run("await fetch('/fixture/end?id=live-1')");
      await waitFor("document.querySelector('[data-testid=\"paged-active-count\"]').textContent === 'Active: 0'", "the running session ended");
      assert.match(await run("return document.querySelector('.shell-main').innerText"), /Needle task/);
      await run("await fetch('/fixture/drop')");
      await waitFor("(await (await fetch('/fixture/requests')).json()).filter(request => request.method === 'WS').length >= 5", "both streams reconnect");
      assert.match(await run("return document.querySelector('.shell-main').innerText"), /Needle task/);

      progress("evaluate: archive, restore and delete");
      await click(id("paged-action-archive"));
      await waitFor(`document.querySelector('${id("paged-detail-ready")}')?.dataset.orgState === "archived"`, "archived");
      await click(id("paged-action-restore"));
      await waitFor(`document.querySelector('${id("paged-detail-ready")}')?.dataset.orgState === "closed"`, "restored");
      await run("window.confirm = message => { window.confirmed = message; return false; }");
      await click(id("paged-action-delete"));
      assert.match(await run("return window.confirmed"), /Permanently delete “Needle task”/);
      assert.equal((await requests()).filter(request => request.body.includes('"delete"')).length, 0, "a cancelled deletion is not sent");
      await run("window.confirm = () => true");
      await click(id("paged-action-delete"));
      await waitFor(`document.querySelector('${id("paged-detail-empty")}') && document.querySelector('${id("paged-empty")}')`, "deleted");
      assert.doesNotMatch(await run("return document.querySelector('.shell-main').innerText"), /Needle task/);

      progress("evaluate: storage errors");
      await run("await fetch('/fixture/break?on=1')");
      await click(id("paged-search-clear"));
      await waitFor(`document.querySelector('${id("paged-history-notice")}')?.innerText.includes("Session storage is temporarily unavailable")`, "an unreadable page is an error");
      assert.equal(await run(`return document.querySelector('${id("paged-empty")}')`), null, "and not an empty list");
      await capture("storage-error");
      await run("await fetch('/fixture/break?on=0')");
      await click(id("paged-retry-history"));

      progress("evaluate: a continuation that failed to start");
      await click(pageRow("retry"));
      await waitFor("document.querySelector('[data-review-source]')", "its ended predecessor is read for the handover");
      await click("[data-review-source]");
      await waitFor("document.querySelector('.shell-main').innerText.includes('Past task 1')", "the handover comes from the predecessor");
      await capture("handover");

      progress("evaluate: resume");
      await click(pageRow("past-0"));
      await waitFor(`document.querySelector('${id("paged-detail-ready")}[data-session-id="past-0"]')`, "details of the session to resume");
      await click(id("paged-action-resume"));
      await click(".session-view-switch button:first-child");
      await waitFor(`${liveRows} === "past-0"`, "a resumed session is running");

      progress("evaluate: back to JSON");
      await run("await openWorkspace('/json')");
      await waitFor(`${liveRows} === "json-live,json-past"`, "the JSON workspace is whole again");
      assert.equal(await run("return document.querySelector('.session-view-switch')"), null);
      const seen = await requests();
      const lists = seen.filter(request => request.method === "GET" && request.url.startsWith("/sessions") && !request.url.slice(1).includes("/"));
      assert.ok(lists.length > 0 && lists.every(request => request.protocol === "1,2"));
      const actions = seen.filter(request => request.url.endsWith("/state")).map(request => JSON.parse(request.body));
      assert.deepEqual(actions.map(sent => `${sent.action} ${sent.token}`), ["archive past-55@0", "restore past-55@1", "delete past-55@2"]);
      exit(0);
    } catch (error) {
      await capture("failure");
      throw error;
    }
  }).catch(error => {
    console.error(error);
    exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  const { mkdtemp, rm } = await import("node:fs/promises");
  const { createRequire } = await import("node:module");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const { fileURLToPath } = await import("node:url");
  const { build } = await import("esbuild");
  const { runShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");
  const { savedSession, startPagedSidecar } = await import("./fixtures/pagedSidecar.mjs");

  const renderer = `
    import { createRoot } from "react-dom/client";
    import App from "./src/App";
    import "./src/styles/tokens.css";
    import "./src/App.css";

    const lifecycle = new Set(), fences = new Set();
    let binding = null;
    const workspace = (path, sessionReadProtocol) => ({
      path, workspaceIdentity: path, repo_root: path, branch: "main", dirty: false,
      lastActiveSessionId: null, activeHarnessIds: ["codex"], activeHarnessRevision: 0, sessionReadProtocol,
    });
    const advice = async () => ({ protocolVersion: 3, recommendations: [], diagnostics: [] });
    const known = {
      platform: "linux",
      getBackendUrl: async () => location.origin,
      onBackendLifecycle: callback => { lifecycle.add(callback); return () => lifecycle.delete(callback); },
      pagedSessionRead: { onFenceEvent: callback => {
        fences.add(callback);
        if (binding) queueMicrotask(() => callback({ kind: "ready", binding }));
        return () => fences.delete(callback);
      } },
      getInitialWorkspace: async () => ({ workspace: null, historyDiagnostic: null }),
      getSettings: async () => ({ hotkeys: {}, defaultHotkeys: {}, debug: { showSessionIds: true, rendererHealthLogMs: 0 } }),
      getShellLayout: async () => ({ preferences: { sessionsWidth: 320, inspectorWidth: 320, sessionsVisible: true, density: "low" }, revision: 0, diagnostic: null }),
      saveShellLayout: async () => ({ ok: true }),
      getLayout: async () => "{}",
      getWorkspaceNavigation: async () => ({ lastCentralSurface: "terminal", revision: 0, diagnostic: null }),
      completeWorkspaceNavigation: async () => ({ ok: true }),
      getWorkspaceHistory: async () => ({ entries: [], recent: [], pinned: [] }),
      getProviderModels: async () => ({ models: [] }),
      getAdviceRecommendations: advice,
      getAdviceRecommendationInbox: async (_path, _url, view) => ({ ...await advice(), view, totals: { toReview: 0, inProgress: 0, needsAttention: 0, history: 0 }, historyWindow: null }),
    };
    window.orkworks = new Proxy(known, {
      get: (target, name) => name in target ? target[name]
        : String(name).startsWith("on") ? () => () => {}
        : ["getBackendToken", "getInitialAppearance", "getPathForFile"].includes(name) ? undefined
        : async () => null,
    });

    let opening = 0;
    window.openWorkspace = async path => {
      for (const callback of lifecycle) callback({ state: "opening" });
      if (binding) for (const callback of fences) callback({ kind: "fenced", fenceToken: binding.fenceToken, reason: "workspace-switched" });
      binding = null;
      const { sessionReadProtocol } = await (await fetch("/fixture/open?workspace=" + path)).json();
      if (sessionReadProtocol === 2) {
        binding = { fenceToken: "opening-" + ++opening, generation: opening, backendUrl: location.origin, workspaceIdentity: path, sessionReadProtocol };
        for (const callback of fences) callback({ kind: "ready", binding });
      }
      for (const callback of lifecycle) callback({ state: "ready", port: Number(location.port), workspace: workspace(path, sessionReadProtocol), historyDiagnostic: null });
    };
    createRoot(document.getElementById("root")).render(<App />);
    const started = setInterval(() => {
      if (lifecycle.size === 0) return;
      clearInterval(started);
      void window.openWorkspace("/json");
    }, 10);
  `;

  test("Electron opens a SQLite workspace: browse, search, open, archive, restore, delete, resume, reconnect, storage errors and back to JSON", async () => {
    const directory = await mkdtemp(join(tmpdir(), "orkworks-paged-workspace-"));
    let sidecar;
    try {
      const bundle = await build({
        stdin: { contents: renderer, resolveDir: fileURLToPath(new URL("../", import.meta.url)), loader: "tsx" },
        bundle: true, write: false, outdir: "/", format: "iife", jsx: "automatic", platform: "browser", logLevel: "silent",
        loader: { ".woff2": "dataurl", ".ttf": "dataurl", ".svg": "dataurl", ".png": "dataurl" },
        define: { "process.env.NODE_ENV": '"production"', "import.meta.env": "{}" },
      });
      const output = extension => bundle.outputFiles.find(file => file.path.endsWith(extension)).text;
      const past = Array.from({ length: 60 }, (_, index) => savedSession(`past-${index}`, "closed", index === 55 ? "Needle task" : `Past task ${index}`));
      sidecar = await startPagedSidecar({
        json: [savedSession("json-live", "active"), savedSession("json-past", "closed")],
        sql: [savedSession("live-1", "active", "Running task"), savedSession("retry", "closed", "Failed continuation", {
          status: "error",
          continuationLineage: { lineageId: "past-1", predecessorSessionId: "past-1", continuationIndex: 1, handoverDigest: "a".repeat(64) },
        }), ...past],
        opening: {
          legacyFiles: { status: "checked", changed: 1, missing: 0, examples: ["sessions/past-1.json"] },
          cleanup: { status: "finished", pendingDeletions: 1 },
          keptWorktrees: [{ preservedWorktreePath: "/fixture/kept", reason: "it has uncommitted changes" }],
        },
        page: { "/fixture.js": output(".js"), "/fixture.css": output(".css") },
      });
      const electron = createRequire(import.meta.url)("electron");
      const linux = process.platform === "linux";
      const headless = linux && !process.env.DISPLAY;
      const launch = [...(linux ? ["--no-sandbox"] : []), fileURLToPath(import.meta.url)];
      const env = { ...process.env, ORKWORKS_PAGED_UI_PROFILE: join(directory, "profile"), ORKWORKS_PAGED_UI_FIXTURE: sidecar.url };
      delete env.ELECTRON_RUN_AS_NODE;
      assertPagedSubprocess(await runShellSubprocess(
        headless ? "xvfb-run" : electron,
        headless ? ["-a", electron, ...launch] : launch,
        { env, logDir: directory, timeout: 60_000 },
      ));
    } finally {
      await sidecar?.close();
      await rm(directory, { recursive: true, force: true });
    }
  });
}
