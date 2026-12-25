import assert from "node:assert/strict";
import { assertPagedSubprocess, trackPagedExit } from "./fixtures/pagedElectronLifecycle.mjs";

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.setPath("userData", process.env.ORKWORKS_PAGED_UI_PROFILE);
  app.disableHardwareAcceleration();
  const progress = stage => console.error("[shell-fixture]", JSON.stringify({ scenario: "paged-sessions-ui", stage }));
  const exit = trackPagedExit(app, progress);
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const window = new BrowserWindow({
      show: false,
      width: 960,
      height: 720,
      webPreferences: { partition: "paged-sessions-ui-fixture" },
    });
    window.webContents.on("console-message", (event) => {
      if (event.level === "error" || event.level === "warning") console.error("[renderer]", event.message);
    });
    progress("loading fixture");
    await window.loadURL(process.env.ORKWORKS_PAGED_UI_FIXTURE);
    progress("evaluate: paged sessions e2e");
    const report = await window.webContents.executeJavaScript("window.pagedUiResult");
    assert.equal(report.ok, true, report.error ?? "paged sessions E2E failed");
    assert.equal(report.protocol1Refused, true);
    assert.ok(report.maxRenderedOptions <= 12, `expected bounded DOM options, saw ${report.maxRenderedOptions}`);
    assert.equal(report.finalLoadedRows, 201);
    assert.equal(report.finalScrollHeight, 201 * 48);
    assert.equal(report.evictedHeadRowToHist050, true);
    assert.equal(report.partialIndicatorAfterEviction, true);
    assert.equal(report.endKeyShiftedVirtualSliceToTail, true);
    assert.equal(report.offPageRecordedBranch, "feat/legacy-branch");
    assert.equal(report.offPageCurrentBranch, "main");
    assert.equal(report.offPageDrifted, true);
    assert.equal(report.offPageResumeDisabled, true);
    assert.equal(report.archivedActiveCount, "Active: 1");
    assert.equal(report.selectionPreservedAcrossFilterAndSearch, true);
    assert.equal(report.keyboardFocusChangedBeforeSelect, true);
    assert.equal(report.activeDescendantMatchedFocus, true);
    assert.equal(report.keyboardEnterSelected, true);
    assert.equal(report.failedArchiveSurfacedAlert, true);
    assert.equal(report.archiveToArchived, true);
    assert.equal(report.restoreToClosed, true);
    assert.equal(report.resumeDispatched, true);
    assert.equal(report.deleteClearedSelection, true);
    assert.equal(report.reconnectPreservedOffPageSelection, true);
    assert.equal(report.workspaceSwitchIsolated, true);
    assert.equal(report.unconfiguredHandlersDisabledMutations, true);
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

  const TOKEN = "fixture-paged-ui-token";
  const CREATED = "2026-01-01T00:00:00Z";
  const GENERATION = "42";

  function makeRow(id, state, overrides = {}) {
    return {
      id,
      createdAt: CREATED,
      revision: "1",
      organizationRevision: "1",
      state,
      recency: 1767225600000000,
      title: `Title ${id}`,
      summary: `Summary ${id}`,
      repository: "/fixture/repo",
      branch: "main",
      harness: "codex",
      model: "gpt-5",
      nativeId: `native-${id}`,
      previewTruncated: false,
      ...(state === "active" ? { lifecyclePhase: "active" } : {}),
      ...overrides,
    };
  }

  function makeDetail(row, { availability, recordedBranch = row.branch, currentBranch = "main" } = {}) {
    return {
      document: {
        id: row.id,
        createdAt: row.createdAt,
        metadataRevision: row.revision,
        repoRoot: row.repository,
        branch: recordedBranch,
        cwd: "/fixture/repo-wt",
        harnessId: row.harness,
        modelId: row.model,
        summary: row.summary,
        terminalOutcome: row.state === "active" ? null : "ended",
        lastActivity: "2026-01-01T00:05:00Z",
        resume: row.nativeId ? { harnessSessionId: row.nativeId } : null,
      },
      recorded: {
        repository: row.repository,
        branch: recordedBranch,
        worktreeRoot: "/fixture/repo-wt",
        harness: row.harness,
        model: row.model,
        summary: row.summary,
        outcome: row.state === "active" ? null : "ended",
        createdAt: row.createdAt,
        lastActivityAt: "2026-01-01T00:05:00Z",
        nativeId: row.nativeId,
      },
      organization: { state: row.state, revision: row.organizationRevision },
      actions: {
        sessionState: row.state,
        sessionActionToken: `token-${row.id}-${row.organizationRevision}`,
        favorited: false,
      },
      availability: {
        worktree: "available",
        plan: "not_checked",
        replay: "available",
        nativeResume: row.state === "closed" ? "available" : "unavailable",
        currentBranch,
        ...availability,
      },
    };
  }

  function wsFrame(value) {
    const bytes = Buffer.from(JSON.stringify(value));
    if (bytes.length < 126) {
      return Buffer.concat([Buffer.from([0x81, bytes.length]), bytes]);
    }
    assert.ok(bytes.length < 65_536);
    const header = Buffer.from([0x81, 126, bytes.length >> 8, bytes.length & 255]);
    return Buffer.concat([header, bytes]);
  }

  test("Electron exercises paged Sessions UI end-to-end across protocol-2 gate, paging, filters, actions, reconnect, and workspace switch", async () => {
    const root = fileURLToPath(new URL("../", import.meta.url));
    const directory = await mkdtemp(join(tmpdir(), "orkworks-paged-ui-electron-"));
    const sockets = new Set();
    const upgrades = [];
    const historyUrls = [];
    const liveRequests = [];
    const actionCalls = [];
    const resumeCalls = [];
    const disposedTerminals = [];

    let wsAHistoryGeneration = Number(GENERATION);
    const wsALive = [makeRow("live-a1", "active")];
    const wsARows = new Map();
    for (let i = 0; i < 250; i++) {
      const id = `hist-${String(i).padStart(3, "0")}`;
      wsARows.set(id, makeRow(id, "closed", { recency: 1767225600000000 - i * 1_000 }));
    }
    wsARows.set("offpage-arch", makeRow("offpage-arch", "archived", {
      branch: "feat/legacy-branch",
      recency: 1767225500000000,
    }));
    wsARows.set("needle-arch", makeRow("needle-arch", "archived", {
      title: "Needle archived item",
      recency: 1767225550000000,
    }));

    const wsBLive = [makeRow("live-b1", "active")];
    const wsBRows = new Map([
      ["wsb-closed-1", makeRow("wsb-closed-1", "closed")],
    ]);

    let activeWorkspace = "/ws-a";
    let firstArchiveFailed = false;
    const archiveRefresh = Promise.withResolvers();
    let wsASocket = null;
    let wsAConnectCount = 0;
    let wsAClosedCount = 0;

    let server;
    try {
      const bundle = await build({
        stdin: {
          resolveDir: root,
          loader: "tsx",
          contents: `
            import { useState } from "react";
            import { createRoot } from "react-dom/client";
            import { PagedSessionsSurface } from "./src/components/PagedSessionsSurface.tsx";

            window.orkworks = { getBackendToken: () => ${JSON.stringify(TOKEN)} };

            let enableProtocol2 = null;
            let switchToWorkspaceB = null;
            let disableMutationHandlers = null;

            function Harness() {
              const [protocol, setProtocol] = useState(1);
              const [workspace, setWorkspace] = useState("/ws-a");
              const [initialSelectedId, setInitialSelectedId] = useState("offpage-arch");
              const [mutationsConfigured, setMutationsConfigured] = useState(true);
              enableProtocol2 = () => setProtocol(2);
              switchToWorkspaceB = () => {
                setInitialSelectedId(null);
                setWorkspace("/ws-b");
              };
              disableMutationHandlers = () => setMutationsConfigured(false);
              return (
                <PagedSessionsSurface
                  binding={{ backendUrl: location.origin, workspaceIdentity: workspace, sessionReadProtocol: protocol }}
                  initialSelectedId={initialSelectedId}
                  viewportHeight={240}
                  rowHeight={48}
                  overscan={2}
                  executeAction={mutationsConfigured ? async (req) => {
                    const resp = await fetch("/fixture/action", {
                      method: "POST",
                      headers: { "Content-Type": "application/json" },
                      body: JSON.stringify(req),
                    });
                    const body = await resp.json().catch(() => ({}));
                    if (!resp.ok) {
                      const err = new Error(body.message || "Action failed");
                      err.status = resp.status;
                      err.reasonCode = body.reason;
                      throw err;
                    }
                    return body;
                  } : undefined}
                  executeResume={mutationsConfigured ? async (req) => {
                    const resp = await fetch("/fixture/resume", {
                      method: "POST",
                      headers: { "Content-Type": "application/json" },
                      body: JSON.stringify(req),
                    });
                    if (!resp.ok) throw new Error("Resume failed");
                    return resp.json();
                  } : undefined}
                  onTerminalDispose={(id) => {
                    void fetch("/fixture/dispose-terminal?id=" + encodeURIComponent(id), { method: "POST" });
                  }}
                />
              );
            }

            const mount = document.createElement("div");
            document.body.appendChild(mount);
            createRoot(mount).render(<Harness />);

            async function waitFor(predicate, label, timeoutMs = 8000) {
              const deadline = Date.now() + timeoutMs;
              while (Date.now() < deadline) {
                const value = await predicate();
                if (value) return value;
                await new Promise(r => setTimeout(r, 20));
              }
              throw new Error("Timed out waiting for: " + label);
            }

            async function getStats() {
              return (await fetch("/fixture/stats")).json();
            }

            window.pagedUiResult = (async () => {
              try {
                // 0. Protocol 1 must refuse admission with zero surface mount and zero network reads
                await new Promise(r => setTimeout(r, 120));
                const statsBefore = await getStats();
                const protocol1Refused =
                  !document.querySelector('[data-testid="paged-sessions-surface"]')
                  && statsBefore.upgrades === 0
                  && statsBefore.historyRequests === 0
                  && statsBefore.liveRequests === 0;

                // Promote to negotiated protocol 2
                enableProtocol2();

                // 1. Wait for initial load (51 rows: 1 live + 50 history) + off-page detail
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-session-id="offpage-arch"]'),
                  "initial off-page detail",
                );
                await waitFor(
                  () => Number(document.querySelector('[data-testid="paged-list-scroller"]')?.getAttribute("data-loaded-rows")) === 51,
                  "initial 51 loaded rows",
                );

                const offPageDetail = document.querySelector('[data-testid="paged-detail-ready"]');
                const offPageRecordedBranch = document.querySelector('[data-testid="paged-recorded-branch"]')?.textContent;
                const offPageCurrentBranch = document.querySelector('[data-testid="paged-current-branch"]')?.textContent;
                const offPageDrifted = Boolean(document.querySelector('[data-testid="paged-branch-drifted"]'));
                const offPageResumeDisabled = Boolean(
                  document.querySelector('[data-testid="paged-action-resume"]')?.disabled,
                );

                // Load 4 older pages deterministically (51 -> 101 -> 151 -> 201 -> 201 evicted cap)
                let maxRenderedOptions = document.querySelectorAll('li[role="option"]').length;
                const expectedCursors = ["offset-50", "offset-100", "offset-150", "offset-200"];
                const expectedLoaded = [101, 151, 201, 201];
                for (let idx = 0; idx < expectedCursors.length; idx++) {
                  const loadOlder = await waitFor(
                    () => {
                      const btn = document.querySelector('[data-testid="paged-load-older"]');
                      return btn && !btn.disabled ? btn : null;
                    },
                    "load older button " + expectedCursors[idx],
                  );
                  loadOlder.click();
                  await waitFor(async () => {
                    const stats = await getStats();
                    const loaded = Number(
                      document.querySelector('[data-testid="paged-list-scroller"]')?.getAttribute("data-loaded-rows"),
                    );
                    const cursorSeen = stats.cursors.includes(expectedCursors[idx]) && loaded === expectedLoaded[idx];
                    if (idx < expectedCursors.length - 1) return cursorSeen;
                    // On the 4th page (offset-200), wait for hasMore=false AND eviction of hist-000..049
                    return cursorSeen
                      && !document.querySelector('[data-testid="paged-load-older"]')
                      && Boolean(document.querySelector('li[role="option"][data-session-id="hist-050"]'));
                  }, "cursor page settled " + expectedCursors[idx]);
                  maxRenderedOptions = Math.max(
                    maxRenderedOptions,
                    document.querySelectorAll('li[role="option"]').length,
                  );
                }
                const scroller = document.querySelector('[data-testid="paged-list-scroller"]');
                const finalLoadedRows = Number(scroller?.getAttribute("data-loaded-rows"));
                const finalScrollHeight = scroller?.scrollHeight ?? 0;
                const evictedHeadRowToHist050 =
                  Boolean(document.querySelector('li[role="option"][data-session-id="hist-050"]'))
                  && !document.querySelector('li[role="option"][data-session-id="hist-000"]');
                const partialIndicatorAfterEviction =
                  !document.querySelector('[data-testid="paged-load-older"]')
                  && Boolean(document.querySelector('[data-testid="paged-partial-indicator"]'));

                // Exercise End/Home keyboard scroll-into-view to verify real virtual-slice shifting
                const pagedListbox = document.querySelector('ul[role="listbox"]');
                pagedListbox.focus();
                pagedListbox.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
                await waitFor(
                  () => scroller.scrollTop > 0
                    && Boolean(document.querySelector('li[role="option"][data-session-id="hist-249"]')),
                  "End key shifted virtual slice to hist-249",
                );
                const endKeyShiftedVirtualSliceToTail =
                  scroller.scrollTop > 0
                  && document.querySelectorAll('li[role="option"]').length <= 12
                  && !document.querySelector('li[role="option"][data-session-id="hist-050"]');
                pagedListbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
                await waitFor(
                  () => scroller.scrollTop === 0
                    && Boolean(document.querySelector('li[role="option"][data-session-id="live-a1"]')),
                  "Home key returned virtual slice to top",
                );

                // 2. State filter & server search preserve active count & off-page selection
                document.querySelector('button[data-filter="archived"]').click();
                await waitFor(
                  () => document.querySelector('li[role="option"][data-session-id="needle-arch"]'),
                  "archived filter rows",
                );
                const archivedActiveCount = document.querySelector('[data-testid="paged-active-count"]')?.textContent;

                const searchInput = document.querySelector('[data-testid="paged-search-input"]');
                const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
                setter.call(searchInput, "needle");
                searchInput.dispatchEvent(new Event("input", { bubbles: true }));
                document.querySelector('[data-testid="paged-search-submit"]').click();
                await waitFor(
                  () => document.querySelectorAll('li[role="option"]').length === 1
                    && document.querySelector('li[role="option"][data-session-id="needle-arch"]'),
                  "search filtered row",
                );
                const selectionPreservedAcrossFilterAndSearch =
                  document.querySelector('[data-testid="paged-detail-ready"]')?.getAttribute("data-session-id")
                    === "offpage-arch";

                // Clear search and return to All
                document.querySelector('[data-testid="paged-search-clear"]').click();
                document.querySelector('button[data-filter="all"]').click();
                await waitFor(
                  () => document.querySelector('li[role="option"][data-session-id="hist-000"]'),
                  "return to all filter",
                );

                // 3. Keyboard navigation moves focus & aria-activedescendant without selecting until Enter
                const listbox = document.querySelector('ul[role="listbox"]');
                listbox.focus();
                listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
                listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
                const focusedEl = await waitFor(
                  () => document.querySelector('li[role="option"][data-focused="true"][data-session-id="hist-000"]'),
                  "keyboard focus on hist-000",
                );
                const keyboardFocusChangedBeforeSelect =
                  document.querySelector('[data-testid="paged-detail-ready"]')?.getAttribute("data-session-id")
                    === "offpage-arch";
                const activeDescendantMatchedFocus =
                  Boolean(focusedEl.id) && listbox.getAttribute("aria-activedescendant") === focusedEl.id;

                listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-session-id="hist-000"]'),
                  "keyboard enter selects hist-000",
                );
                const keyboardEnterSelected =
                  document.querySelector('li[role="option"][data-session-id="hist-000"]')?.getAttribute("aria-selected")
                    === "true";

                // 4. Failed archive surfaces alert without portraying saved; retry succeeds -> restore -> resume
                document.querySelector('[data-testid="paged-action-archive"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-mutation-error"]'),
                  "failed archive alert",
                );
                // Keep history pending while detail reloads and the user dismisses the failure.
                await waitFor(
                  () => document.querySelector('[data-testid="paged-action-archive"]:disabled'),
                  "failed archive still refreshing",
                );
                const failedArchiveSurfacedAlert =
                  document.querySelector('[data-testid="paged-detail-ready"]')?.getAttribute("data-org-state")
                    === "closed";
                document.querySelector('[data-testid="paged-dismiss-mutation-error"]').click();
                await waitFor(
                  () => !document.querySelector('[data-testid="paged-mutation-error"]'),
                  "mutation error dismissed",
                );
                await fetch("/fixture/release-archive-refresh");
                await waitFor(
                  () => document.querySelector('[data-testid="paged-action-archive"]:enabled'),
                  "archive retry ready",
                );
                if (document.querySelector('[data-testid="paged-mutation-error"]')) {
                  throw new Error("Dismissed archive error returned after refresh");
                }

                document.querySelector('[data-testid="paged-action-archive"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-org-state="archived"]'),
                  "archive succeeded",
                );
                const archiveToArchived = Boolean(document.querySelector('[data-testid="paged-action-restore"]'));

                document.querySelector('[data-testid="paged-action-restore"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-org-state="closed"]'),
                  "restore succeeded",
                );
                const restoreToClosed = Boolean(document.querySelector('[data-testid="paged-action-archive"]'));

                document.querySelector('[data-testid="paged-action-resume"]').click();
                await waitFor(async () => {
                  const stats = await getStats();
                  const btn = document.querySelector('[data-testid="paged-action-resume"]');
                  return stats.resumeCount === 1 && btn && !btn.textContent?.includes("Resuming");
                }, "resume dispatched and settled");
                const resumeDispatched = true;

                // Select hist-001 and delete it
                document.querySelector('li[role="option"][data-session-id="hist-001"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-session-id="hist-001"]'),
                  "select hist-001",
                );
                document.querySelector('[data-testid="paged-action-delete"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-empty"]')
                    && !document.querySelector('li[role="option"][data-session-id="hist-001"]'),
                  "delete cleared selection and row",
                );
                const deleteClearedSelection = true;

                // 5. Select offpage-arch and trigger stream gap -> REST fallback -> stream recovery
                document.querySelector('button[data-filter="archived"]').click();
                await waitFor(
                  () => document.querySelector('li[role="option"][data-session-id="offpage-arch"]'),
                  "find offpage-arch",
                );
                document.querySelector('li[role="option"][data-session-id="offpage-arch"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-session-id="offpage-arch"]'),
                  "reselect offpage-arch",
                );
                document.querySelector('button[data-filter="all"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-off-page="true"]'),
                  "offpage-arch off-page on all",
                );
                await fetch("/fixture/trigger-gap", { method: "POST" });
                await waitFor(
                  () => document.querySelector('[data-testid="paged-reconnecting"]'),
                  "reconnecting notice shown",
                );
                await waitFor(async () => {
                  const stats = await getStats();
                  return stats.liveRequests >= 1 && !document.querySelector('[data-testid="paged-reconnecting"]');
                }, "REST fallback read and stream reconnected");
                const reconnectPreservedOffPageSelection =
                  document.querySelector('[data-testid="paged-detail-ready"]')?.getAttribute("data-session-id")
                    === "offpage-arch"
                  && document.querySelector('[data-testid="paged-detail-ready"]')?.getAttribute("data-off-page")
                    === "true";

                // 6. Workspace switch to /ws-b isolates state and disposes /ws-a
                await fetch("/fixture/switch-workspace?ws=%2Fws-b", { method: "POST" });
                switchToWorkspaceB();
                await waitFor(
                  () => document.querySelector('li[role="option"][data-session-id="live-b1"]')
                    && document.querySelector('li[role="option"][data-session-id="wsb-closed-1"]')
                    && !document.querySelector('li[role="option"][data-session-id="live-a1"]')
                    && document.querySelector('[data-testid="paged-detail-empty"]'),
                  "workspace B mounted cleanly",
                );
                const workspaceSwitchIsolated = true;

                // 7. Omitting executeAction/executeResume on PagedSessionsSurface disables all mutations on a resumable closed row
                disableMutationHandlers();
                document.querySelector('li[role="option"][data-session-id="wsb-closed-1"]').click();
                await waitFor(
                  () => document.querySelector('[data-testid="paged-detail-ready"][data-session-id="wsb-closed-1"]'),
                  "select wsb-closed-1 with unconfigured handlers",
                );
                const archiveBtn = document.querySelector('[data-testid="paged-action-archive"]');
                const deleteBtn = document.querySelector('[data-testid="paged-action-delete"]');
                const resumeBtn = document.querySelector('[data-testid="paged-action-resume"]');
                const unconfiguredHandlersDisabledMutations =
                  Boolean(archiveBtn?.disabled) && Boolean(deleteBtn?.disabled) && Boolean(resumeBtn?.disabled);

                return {
                  ok: Boolean(offPageDetail),
                  protocol1Refused,
                  maxRenderedOptions,
                  finalLoadedRows,
                  finalScrollHeight,
                  evictedHeadRowToHist050,
                  partialIndicatorAfterEviction,
                  endKeyShiftedVirtualSliceToTail,
                  offPageRecordedBranch,
                  offPageCurrentBranch,
                  offPageDrifted,
                  offPageResumeDisabled,
                  archivedActiveCount,
                  selectionPreservedAcrossFilterAndSearch,
                  keyboardFocusChangedBeforeSelect,
                  activeDescendantMatchedFocus,
                  keyboardEnterSelected,
                  failedArchiveSurfacedAlert,
                  archiveToArchived,
                  restoreToClosed,
                  resumeDispatched,
                  deleteClearedSelection,
                  reconnectPreservedOffPageSelection,
                  workspaceSwitchIsolated,
                  unconfiguredHandlersDisabledMutations,
                };
              } catch (error) {
                return { ok: false, error: error instanceof Error ? error.stack || error.message : String(error) };
              }
            })();
          `,
        },
        bundle: true,
        write: false,
        platform: "browser",
        jsx: "automatic",
      });

      function currentStore() {
        return activeWorkspace === "/ws-a"
          ? { live: wsALive, rows: wsARows, generation: String(wsAHistoryGeneration) }
          : { live: wsBLive, rows: wsBRows, generation: "1" };
      }

      function readBody(req) {
        return new Promise((resolve, reject) => {
          const chunks = [];
          req.on("data", chunk => chunks.push(chunk));
          req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
          req.on("error", reject);
        });
      }

      const seenCursors = [];

      server = createServer(async (request, response) => {
        const parsed = new URL(request.url, "http://127.0.0.1");
        if (parsed.pathname === "/") {
          response.setHeader("Content-Type", "text/html");
          response.end('<!doctype html><html><body><script src="/fixture.js"></script></body></html>');
          return;
        }
        if (parsed.pathname === "/fixture.js") {
          response.setHeader("Content-Type", "text/javascript");
          response.end(bundle.outputFiles[0].text);
          return;
        }
        if (parsed.pathname === "/fixture/stats") {
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({
            upgrades: upgrades.length,
            historyRequests: historyUrls.length,
            liveRequests: liveRequests.length,
            resumeCount: resumeCalls.length,
            cursors: seenCursors,
          }));
          return;
        }
        if (parsed.pathname === "/fixture/trigger-gap") {
          if (wsASocket && !wsASocket.destroyed) {
            wsASocket.write(wsFrame({
              version: 2,
              instance: `ws-a-${wsAConnectCount}`,
              reset: false,
              base: 4,
              sequence: 5,
              changed: [],
              removed: [],
              history_changed: String(wsAHistoryGeneration),
            }));
          }
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ ok: true }));
          return;
        }
        if (parsed.pathname === "/fixture/switch-workspace") {
          activeWorkspace = parsed.searchParams.get("ws") || "/ws-b";
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ ok: true }));
          return;
        }
        if (parsed.pathname === "/fixture/dispose-terminal") {
          disposedTerminals.push(parsed.searchParams.get("id"));
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ ok: true }));
          return;
        }
        if (parsed.pathname === "/fixture/action") {
          const body = JSON.parse(await readBody(request));
          actionCalls.push(body);
          if (body.action === "archive" && !firstArchiveFailed) {
            firstArchiveFailed = true;
            response.writeHead(503, { "Content-Type": "application/json" });
            response.end(JSON.stringify({ reason: "storage_busy", message: "Storage busy" }));
            return;
          }
          const existing = wsARows.get(body.id);
          if (existing) {
            wsAHistoryGeneration += 1;
            const nextOrgRev = String(Number(existing.organizationRevision) + 1);
            if (body.action === "archive") {
              wsARows.set(body.id, { ...existing, state: "archived", organizationRevision: nextOrgRev });
            } else if (body.action === "restore") {
              wsARows.set(body.id, { ...existing, state: "closed", organizationRevision: nextOrgRev });
            } else if (body.action === "delete") {
              wsARows.delete(body.id);
            }
          }
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ ok: true }));
          return;
        }
        if (parsed.pathname === "/fixture/resume") {
          const body = JSON.parse(await readBody(request));
          resumeCalls.push(body);
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ ok: true }));
          return;
        }
        if (parsed.pathname === "/sessions/live") {
          liveRequests.push(request.headers["x-orkworks-renderer-token"]);
          const store = currentStore();
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({ rows: store.live }));
          return;
        }
        if (parsed.pathname === "/fixture/release-archive-refresh") {
          archiveRefresh.resolve();
          response.end();
          return;
        }
        if (parsed.pathname === "/sessions/history") {
          if (firstArchiveFailed) await archiveRefresh.promise;
          historyUrls.push(request.url);
          const cursor = parsed.searchParams.get("cursor");
          if (cursor) seenCursors.push(cursor);
          const store = currentStore();
          const state = parsed.searchParams.get("state") || "all";
          const q = (parsed.searchParams.get("q") || "").trim().toLowerCase();
          const limit = Number(parsed.searchParams.get("limit") || "50");
          const offset = cursor ? Number(cursor.replace("offset-", "")) : 0;
          const allMatching = [...store.rows.values()]
            .filter(r => {
              if (state === "all") return r.state !== "archived";
              return r.state === state;
            })
            .filter(r => !q || `${r.title} ${r.summary ?? ""} ${r.id}`.toLowerCase().includes(q))
            .sort((a, b) => b.recency - a.recency || a.id.localeCompare(b.id));
          const pageRows = allMatching.slice(offset, offset + limit);
          const nextOffset = offset + pageRows.length;
          const hasMore = nextOffset < allMatching.length;
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify({
            rows: pageRows,
            generation: store.generation,
            cursor: hasMore ? `offset-${nextOffset}` : null,
            hasMore,
          }));
          return;
        }
        if (parsed.pathname.startsWith("/sessions/")) {
          const id = decodeURIComponent(parsed.pathname.slice("/sessions/".length));
          const store = currentStore();
          const row = store.live.find(r => r.id === id) ?? store.rows.get(id);
          if (!row) {
            response.writeHead(404, { "Content-Type": "application/json" });
            response.end(JSON.stringify({ reasonCode: "session_not_found" }));
            return;
          }
          const detail = id === "offpage-arch"
            ? makeDetail(row, {
              recordedBranch: "feat/legacy-branch",
              currentBranch: "main",
              availability: { worktree: "missing", plan: "unavailable", replay: "available", nativeResume: "missing" },
            })
            : makeDetail(row);
          response.setHeader("Content-Type", "application/json");
          response.end(JSON.stringify(detail));
          return;
        }
        response.writeHead(404).end();
      });

      server.on("upgrade", (request, socket) => {
        sockets.add(socket);
        socket.once("close", () => sockets.delete(socket));
        socket.on("error", () => socket.destroy());
        const parsed = new URL(request.url, "http://127.0.0.1");
        const ws = parsed.searchParams.get("workspace");
        upgrades.push({ url: request.url, protocols: request.headers["sec-websocket-protocol"] });
        const accept = createHash("sha1")
          .update(request.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
          .digest("base64");
        const headers = [
          "HTTP/1.1 101 Switching Protocols",
          "Upgrade: websocket",
          "Connection: Upgrade",
          "Sec-WebSocket-Protocol: orkworks.v1",
          "Sec-WebSocket-Accept: " + accept,
          "",
          "",
        ].join("\r\n");

        if (ws === "/ws-a") {
          wsAConnectCount += 1;
          wsASocket = socket;
          socket.once("data", () => socket.end());
          socket.once("close", () => {
            wsAClosedCount += 1;
            if (wsASocket === socket) wsASocket = null;
          });
          socket.write(Buffer.concat([
            Buffer.from(headers),
            wsFrame({
              version: 2,
              instance: `ws-a-${wsAConnectCount}`,
              reset: true,
              sequence: 0,
              changed: wsALive,
              removed: [],
              history_changed: String(wsAHistoryGeneration),
            }),
          ]));
        } else {
          socket.once("data", () => socket.end());
          socket.write(Buffer.concat([
            Buffer.from(headers),
            wsFrame({
              version: 2,
              instance: "ws-b-1",
              reset: true,
              sequence: 0,
              changed: wsBLive,
              removed: [],
              history_changed: "1",
            }),
          ]));
        }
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
        ORKWORKS_PAGED_UI_PROFILE: join(directory, "profile"),
        ORKWORKS_PAGED_UI_FIXTURE: `http://127.0.0.1:${server.address().port}/`,
      };
      delete env.ELECTRON_RUN_AS_NODE;
      const result = await runShellSubprocess(
        headless ? "xvfb-run" : electron,
        headless ? ["-a", electron, ...launch] : launch,
        { env, logDir: directory, timeout: 30_000 },
      );
      assertPagedSubprocess(result);

      // Verify server-side protocol & security receipts
      assert.ok(upgrades.length >= 3, `expected initial + reconnect + workspace-switch upgrades, saw ${upgrades.length}`);
      assert.equal(upgrades[0].url, "/workspace/updates?workspace=%2Fws-a&sessionReadProtocol=2");
      assert.equal(upgrades[0].protocols, `orkworks.v1, orkworks.token.${TOKEN}`);
      assert.equal(upgrades.at(-1).url, "/workspace/updates?workspace=%2Fws-b&sessionReadProtocol=2");
      assert.ok(wsAClosedCount >= 2, "expected /ws-a sockets to close on gap and workspace switch");
      assert.ok(liveRequests.length >= 1, "expected at least one authenticated REST /sessions/live fallback read");
      assert.ok(liveRequests.every(t => t === TOKEN), "all REST live fallback reads must send renderer token");
      assert.deepEqual(seenCursors, ["offset-50", "offset-100", "offset-150", "offset-200"]);
      assert.ok(historyUrls.some(u => u.includes("state=archived") && u.includes("q=needle")));
      assert.deepEqual(actionCalls.map(a => a.action), ["archive", "archive", "restore", "delete"]);
      assert.equal(actionCalls[1].id, "hist-000");
      assert.match(actionCalls[1].token, /^token-hist-000-\d+$/);
      assert.equal(resumeCalls.length, 1);
      assert.equal(resumeCalls[0].id, "hist-000");
      assert.ok(disposedTerminals.includes("hist-000"));
      assert.ok(disposedTerminals.includes("hist-001"));
      assert.ok(!disposedTerminals.includes("wsb-closed-1"));
    } finally {
      archiveRefresh.resolve();
      for (const socket of sockets) socket.destroy();
      if (server) await new Promise(resolve => server.close(resolve));
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
