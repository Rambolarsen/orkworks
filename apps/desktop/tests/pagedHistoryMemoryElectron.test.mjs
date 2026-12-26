// The accepted renderer budget of docs/superpowers/specs/2026-11-01-sqlite-session-storage-design.md:
// browsing 100,000 past sessions keeps at most 200 of them loaded, and at most 10 MiB
// more memory than the same browsing among 724.
import assert from "node:assert/strict";
import { assertPagedSubprocess, trackPagedExit } from "./fixtures/pagedElectronLifecycle.mjs";

const LIVE = 5;
const MOST_LOADED = 200;
const MOST_GROWTH = 10 * 1024 * 1024;
const PAGES = 12;

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.setPath("userData", process.env.ORKWORKS_PAGED_UI_PROFILE);
  app.disableHardwareAcceleration();
  app.commandLine.appendSwitch("js-flags", "--expose-gc");
  app.commandLine.appendSwitch("enable-precise-memory-info");
  const progress = stage => console.error("[shell-fixture]", JSON.stringify({ scenario: "paged-memory", stage }));
  const exit = trackPagedExit(app, progress);
  progress("waiting for app ready");

  async function browse(url) {
    const window = new BrowserWindow({ show: false, width: 1280, height: 800, webPreferences: { partition: url } });
    await window.loadURL(url);
    const run = source => window.webContents.executeJavaScript(`(async () => { ${source} })()`);
    const waitFor = async (condition, label) => {
      const deadline = Date.now() + 20_000;
      while (Date.now() < deadline) {
        if (await run(`return Boolean(${condition})`)) return;
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      throw new Error(`Timed out: ${label}\n${await run("return document.body.innerText")}`);
    };
    const pagesRead = "(await (await fetch('/fixture/requests')).json()).filter(request => request.url.startsWith('/sessions/history')).length";
    const older = "document.querySelector('[data-testid=\"paged-load-older\"]')";
    const loadedRows = "Number(document.querySelector('[data-testid=\"paged-list-scroller\"]')?.dataset.loadedRows)";
    await waitFor("document.querySelector('#sessions-list [data-session-id]')", "the app is ready");
    await run("await openWorkspace('/sql')");
    await waitFor("document.querySelector('.session-view-switch button:last-child')", "a SQLite workspace");
    await run("document.querySelector('.session-view-switch button:last-child').click()");
    await waitFor(`${loadedRows} === ${LIVE + 50}`, "first page");
    for (let page = 2; page <= PAGES; page++) {
      await waitFor(`${older} && !${older}.disabled`, `page ${page} can be read`);
      await run(`${older}.click()`);
      await waitFor(`${pagesRead} >= ${page}`, `page ${page}`);
    }
    await waitFor(`${older} && !${older}.disabled`, "the last page is shown");
    const loaded = await run(`return ${loadedRows}`);
    const heap = await run(`
      for (let i = 0; i < 5; i++) { gc(); await new Promise(resolve => setTimeout(resolve, 100)); }
      return performance.memory.usedJSHeapSize;`);
    window.destroy();
    return { loaded, heap };
  }

  app.on("window-all-closed", () => {});
  app.whenReady().then(async () => {
    const [small, large] = JSON.parse(process.env.ORKWORKS_PAGED_UI_FIXTURE);
    progress("evaluate: warm-up");
    await browse(small);
    progress("evaluate: 724 past sessions");
    const few = await browse(small);
    progress("evaluate: 100,000 past sessions");
    const many = await browse(large);
    console.error("[paged-memory]", JSON.stringify({ few, many }));
    for (const { loaded } of [few, many]) assert.ok(loaded > LIVE + 150 && loaded <= MOST_LOADED + LIVE, `${loaded} rows are loaded`);
    assert.ok(many.heap - few.heap <= MOST_GROWTH, `memory grew by ${many.heap - few.heap} bytes`);
    exit(0);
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
  const { runShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");
  const { buildPagedWorkspacePage } = await import("./fixtures/pagedWorkspacePage.mjs");
  const { savedSession, startPagedSidecar } = await import("./fixtures/pagedSidecar.mjs");

  test("Electron keeps memory bounded while browsing 100,000 past sessions", async context => {
    const directory = await mkdtemp(join(tmpdir(), "orkworks-paged-memory-"));
    const sidecars = [];
    try {
      const page = await buildPagedWorkspacePage();
      for (const count of [724, 100_000]) {
        const live = Array.from({ length: LIVE }, (_, index) => savedSession(`live-${index}`, "active", `Running task ${index}`));
        const past = Array.from({ length: count }, (_, index) => savedSession(`past-${index}`, "closed", `Past task ${index}`));
        const opening = { legacyFiles: { status: "checked", changed: 0, missing: 0, examples: [] }, cleanup: { status: "finished", pendingDeletions: 0 }, keptWorktrees: [] };
        sidecars.push(await startPagedSidecar({ json: [savedSession("json-live", "active")], sql: [...live, ...past], opening, page }));
      }
      const electron = createRequire(import.meta.url)("electron");
      const linux = process.platform === "linux";
      const headless = linux && !process.env.DISPLAY;
      const launch = [...(linux ? ["--no-sandbox"] : []), fileURLToPath(import.meta.url)];
      const env = {
        ...process.env,
        ORKWORKS_PAGED_UI_PROFILE: join(directory, "profile"),
        ORKWORKS_PAGED_UI_FIXTURE: JSON.stringify(sidecars.map(sidecar => sidecar.url)),
      };
      delete env.ELECTRON_RUN_AS_NODE;
      const result = await runShellSubprocess(
        headless ? "xvfb-run" : electron,
        headless ? ["-a", electron, ...launch] : launch,
        { env, logDir: directory, timeout: 60_000 },
      );
      assertPagedSubprocess(result);
      context.diagnostic(result.stderr.split("\n").find(line => line.startsWith("[paged-memory]")));
    } finally {
      for (const sidecar of sidecars) await sidecar.close();
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
