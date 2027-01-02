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
      await click('[data-shell-command="jump-to-session"]');
      await waitFor("document.querySelector('.session-jump-scope')", "Jump to Session opens on SQLite workspace");
      const sqlJumpScope = await run("return document.querySelector('.session-jump-scope').textContent");
      assert.match(sqlJumpScope, /Running sessions/);
      assert.match(sqlJumpScope, /All sessions/);
      assert.doesNotMatch(sqlJumpScope, /All workspace states/);
      assert.equal(await run("return document.querySelector('[data-jump-open-all-sessions]')?.textContent"), "Open All sessions");
      await run(`const input = document.querySelector('#session-jump-input');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, "Needle task");
        input.dispatchEvent(new Event("input", { bubbles: true }));`);
      await waitFor("document.querySelector('.session-jump-empty')", "unloaded history search shows no-match copy");
      assert.match(await run("return document.querySelector('.session-jump-empty').textContent"), /No matching running sessions/);
      assert.equal(await run("return document.querySelector('[data-jump-open-all-sessions]')?.textContent"), "Search in All sessions");
      await click('[data-jump-open-all-sessions]');
      await waitFor("!document.querySelector('.session-jump-dialog')", "Jump to Session closes on All sessions handoff");
      await waitFor(`document.querySelector('.session-view-switch button:last-child')?.getAttribute('aria-pressed') === 'true'`, "handoff switches to All sessions");
      await waitFor(`document.querySelector('${id("paged-search-input")}')?.value === 'Needle task'`, "handoff carries query to All sessions search");
      assert.equal(await run(`return document.activeElement === document.querySelector('${id("paged-search-input")}')`), true, "handoff focuses All sessions search input");
      await waitFor(`document.querySelector('${pageRow("past-55")}')`, "handoff runs search and finds unloaded past session");
      // When All sessions is already mounted on a narrower filter (Active), a new Jump handoff resets to All.
      await click('[data-filter="active"]');
      await waitFor(`document.querySelector('[data-filter="active"]')?.getAttribute('aria-pressed') === 'true'`, "Active filter selected in All sessions");
      await click('[data-shell-command="jump-to-session"]');
      await waitFor("document.querySelector('#session-jump-input')", "Jump reopens from All sessions");
      await run(`const input = document.querySelector('#session-jump-input');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, "Needle task");
        input.dispatchEvent(new Event("input", { bubbles: true }));`);
      await click('[data-jump-open-all-sessions]');
      await waitFor(`document.querySelector('[data-filter="all"]')?.getAttribute('aria-pressed') === 'true'`, "handoff resets Active filter to All");
      await waitFor(`document.querySelector('${pageRow("past-55")}')`, "handoff finds unloaded past session after resetting filter");
      await click(".session-view-switch button:first-child");
      await waitFor(`${liveRows} === "live-1"`, "returns to Running view after handoff check");
      // Collapsing and reopening Sessions must not replay the already-consumed Jump handoff.
      await click('[aria-label="Collapse sidebar"]');
      await waitFor(`!document.querySelector('[data-shell-region="sessions"]')`, "sidebar collapses");
      await click('[aria-label="Expand sidebar"]');
      await waitFor(`${liveRows} === "live-1"`, "reopening sidebar keeps Running active without replaying handoff");
      assert.equal(await run("return document.querySelector('.session-view-switch button:first-child')?.getAttribute('aria-pressed')"), "true");
      await waitFor("document.querySelectorAll('[data-storage-notice]').length === 3", "leftovers are shown");
      await capture("running");
      for (const left of [2, 1, 0]) {
        await click("[data-storage-notice] button");
        await waitFor(`document.querySelectorAll("[data-storage-notice]").length === ${left}`, "notices are dismissed one by one");
      }

      progress("evaluate: browse and search");
      await click(".session-view-switch button:last-child");
      await waitFor(`document.querySelector('${id("paged-list-scroller")}')?.dataset.loadedRows === "51"`, "first page");
      const separator = '[role="separator"][aria-label="Sessions width"]';
      for (const [key, width] of [["Home", 200], ["End", 320]]) {
        await run(`document.querySelector('${separator}').dispatchEvent(new KeyboardEvent("keydown", { key: "${key}", bubbles: true }))`);
        await waitFor(`document.querySelector('${separator}').getAttribute("aria-valuenow") === "${width}"`, "resize Sessions");
        const layout = await run(`
          const scroller = document.querySelector('${id("paged-list-scroller")}');
          const row = document.querySelector('${pageRow("past-0")}');
          const title = row.querySelector('${id("paged-row-title")}');
          const tool = row.querySelector('.harness-icon')?.getBoundingClientRect();
          const state = row.querySelector('${id("paged-row-state")}').getBoundingClientRect();
          const branch = row.querySelector('${id("paged-row-branch")}');
          return {
            rowHeight: row.offsetHeight, listHeight: scroller.scrollHeight,
            fits: scroller.scrollWidth === scroller.clientWidth,
            titleAbove: title.getBoundingClientRect().bottom <= state.top,
            toolLeading: !!tool && tool.right < state.left && tool.top < state.top && tool.bottom > state.top,
            fullWidth: title.clientWidth >= row.clientWidth - 42 && title.getBoundingClientRect().left === state.left,
            branchAfterState: branch.getBoundingClientRect().left > state.right,
            hoverDetails: [title, branch].every(el => el.scrollWidth > el.clientWidth && el.title === el.textContent),
          };`);
        await capture(`paged-${width}`);
        assert.deepEqual(layout, {
          rowHeight: 48, listHeight: 51 * 48, fits: true, titleAbove: true, toolLeading: true, fullWidth: true,
          branchAfterState: true, hoverDetails: true,
        }, `history rows at ${width}px`);
      }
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
      const wsBeforeDrop = (await requests()).filter(request => request.method === "WS").length;
      await run("await fetch('/fixture/drop')");
      await waitFor(`(await (await fetch('/fixture/requests')).json()).filter(request => request.method === 'WS').length >= ${wsBeforeDrop + 2}`, "both streams reconnect");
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
      await click('[data-shell-command="jump-to-session"]');
      await waitFor("document.querySelector('.session-jump-empty')", "Jump to Session shows empty state with zero running sessions");
      assert.match(await run("return document.querySelector('.session-jump-empty').textContent"), /No running sessions in this workspace/);
      await click('[aria-label="Close Jump to Session"]');
      await waitFor("!document.querySelector('.session-jump-dialog')", "Jump to Session closes after empty check");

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
      progress("evaluate: context menu targets a different row");
      const list = '[role="listbox"][aria-label="Sessions"]';
      const menu = '[role="menu"][aria-label="Actions for Past task 1"]';
      const openMouse = async () => {
        await run(`document.querySelector('${pageRow("past-1")}').dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }))`);
        await waitFor(`document.querySelector('${menu} button:enabled')`, "right-click actions for Past task 1");
      };
      await openMouse();
      await run("window.confirm = message => { window.confirmed = message; return false; }");
      await run(`[...document.querySelectorAll('${menu} button')].find(b => b.textContent.startsWith("Delete")).click()`);
      assert.match(await run("return window.confirmed"), /Past task 1/);
      await openMouse();
      await run("await fetch('/fixture/end?id=past-1')");
      await waitFor(`!document.querySelector('${menu} button:enabled')`, "stale menu retired");
      // A history refresh retires the menu before the replacement page arrives.
      const loadedRow = session => `document.querySelector('${list}[aria-busy="false"] [data-session-id="${session}"]')`;
      await waitFor(loadedRow("past-1"), "the revised menu target is back in the list");
      const key = (name, shiftKey = false) => run(`document.querySelector('${list}').dispatchEvent(new KeyboardEvent("keydown", { key: "${name}", shiftKey: ${shiftKey}, bubbles: true, cancelable: true }))`);
      await key("ArrowDown");
      await waitFor(`document.querySelector('${pageRow("past-1")}')?.dataset.focused === "true"`, "ArrowDown focuses Past task 1");
      await key("F10", true);
      await waitFor(`document.querySelector('${menu} button:enabled')`, "keyboard actions for the focused row");
      await run(`[...document.querySelectorAll('${menu} button')].find(b => b.textContent === "Archive").click()`);
      await waitFor(`${loadedRow("past-0")} && !${loadedRow("past-1")}`, "only the menu target was archived");
      assert.equal(await run(`return document.querySelector('${id("paged-detail-ready")}').dataset.sessionId`), "past-0");
      assert.equal(await run(`return document.activeElement === document.querySelector('${list}')`), true);
      await click(id("paged-action-resume"));
      await click(".session-view-switch button:first-child");
      await waitFor(`${liveRows} === "past-0"`, "a resumed session is running");

      progress("evaluate: back to JSON");
      await run("await openWorkspace('/json')");
      await waitFor(`${liveRows} === "json-live,json-past"`, "the JSON workspace is whole again");
      assert.equal(await run("return document.querySelector('.session-view-switch')"), null);
      await click('[data-shell-command="jump-to-session"]');
      await waitFor("document.querySelector('.session-jump-scope')", "Jump to Session opens on JSON workspace");
      const jsonJumpScope = await run("return document.querySelector('.session-jump-scope').textContent");
      assert.match(jsonJumpScope, /All loaded sessions/);
      assert.match(jsonJumpScope, /All workspace states/);
      assert.equal(await run("return document.querySelector('[data-jump-open-all-sessions]')"), null);
      await click('[aria-label="Close Jump to Session"]');
      await waitFor("!document.querySelector('.session-jump-dialog')", "Jump to Session closes on JSON workspace");
      const seen = await requests();
      const lists = seen.filter(request => request.method === "GET" && request.url.startsWith("/sessions") && !request.url.slice(1).includes("/"));
      assert.ok(lists.length > 0 && lists.every(request => request.protocol === "1,2"));
      const actions = seen.filter(request => request.url.endsWith("/state")).map(request => JSON.parse(request.body));
      assert.deepEqual(actions.map(sent => `${sent.action} ${sent.token}`), ["archive past-55@0", "restore past-55@1", "delete past-55@2", "archive past-1@1"]);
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
  const { runShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");
  const { buildPagedWorkspacePage } = await import("./fixtures/pagedWorkspacePage.mjs");
  const { savedSession, startPagedSidecar } = await import("./fixtures/pagedSidecar.mjs");

  test("Electron opens a SQLite workspace: browse, search, open, archive, restore, delete, resume, reconnect, storage errors and back to JSON", async () => {
    const directory = await mkdtemp(join(tmpdir(), "orkworks-paged-workspace-"));
    let sidecar;
    try {
      const past = Array.from({ length: 60 }, (_, index) => savedSession(`past-${index}`, "closed", index === 55 ? "Needle task" : `Past task ${index}`));
      past[0].label = "Review the deployment checklist and confirm the staging environment is ready";
      past[0].facts.branch = "feature/staging-environment-deployment-checklist-and-release-validation";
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
        page: await buildPagedWorkspacePage(),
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
