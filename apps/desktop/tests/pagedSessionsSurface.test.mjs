import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { formatActionPreconditionToken } from "../src/pagedSessionWire.ts";
import { projectPagedSessionsList, projectSelectedSessionDetail } from "../src/pagedSessionsViewModel.ts";

const require = createRequire(import.meta.url);
const surfaceEntry = fileURLToPath(new URL("../src/components/PagedSessionsSurface.tsx", import.meta.url));
const compiled = await build({
  entryPoints: [surfaceEntry],
  bundle: true,
  write: false,
  platform: "node",
  format: "cjs",
  packages: "external",
});
const mod = { exports: {} };
new Function("require", "module", "exports", compiled.outputFiles[0].text)(require, mod, mod.exports);
const { PagedSessionsView, preconditionFromDetailView } = mod.exports;

const CREATED = "2026-01-01T00:00:00Z";

function summary(id, state = "closed", overrides = {}) {
  return {
    id,
    createdAt: CREATED,
    revision: "1",
    organizationRevision: "1",
    state,
    recency: 1_000,
    title: `Session ${id}`,
    summary: `Summary for ${id}`,
    repository: "/work/repo",
    branch: "main",
    harness: "codex",
    model: "gpt-5",
    nativeId: `native-${id}`,
    previewTruncated: false,
    ...overrides,
  };
}

function liveRow(id) {
  return { ...summary(id, "active"), lifecyclePhase: "active" };
}

function snapshot(overrides = {}) {
  return {
    source: "stream",
    live: [liveRow("live-1")],
    query: { state: "all" },
    history: {
      rows: [summary("closed-1", "closed")],
      status: "ready",
      generation: "5",
      hasEarlier: false,
      hasMore: false,
    },
    selection: null,
    pendingActions: {},
    pendingResumes: {},
    lastMutationError: null,
    ...overrides,
  };
}

function renderView(snap, extraProps = {}) {
  return renderToStaticMarkup(createElement(PagedSessionsView, {
    listView: projectPagedSessionsList(snap),
    detailView: projectSelectedSessionDetail(snap),
    canRunAction: true,
    canRunResume: true,
    query: snap.query,
    searchText: snap.query.q ?? "",
    scrollTop: 0,
    viewportHeight: 240,
    rowHeight: 48,
    overscan: 2,
    focusedSessionId: null,
    onQueryStateChange() {},
    onSearchTextChange() {},
    onSearchSubmit() {},
    onScrollTopChange() {},
    onSelectSession() {},
    onLoadOlder() {},
    onRetryHistory() {},
    onRetryDetail() {},
    onDismissMutationError() {},
    onAction() {},
    onResume() {},
    onListKeyDown() {},
    ...extraProps,
  }));
}

test("preconditionFromDetailView derives the exact rendered action token and returns null when detail is not ready", () => {
  assert.equal(preconditionFromDetailView(null), null);
  assert.equal(
    preconditionFromDetailView(projectSelectedSessionDetail(snapshot({
      selection: { id: "s-1", createdAt: CREATED, status: "loading" },
    }))),
    null,
  );
  const readyDetail = projectSelectedSessionDetail(snapshot({
    selection: {
      id: "s-1",
      createdAt: CREATED,
      status: "ready",
      detail: {
        document: { id: "s-1", createdAt: CREATED, metadataRevision: "2" },
        organization: { state: "closed", revision: "7" },
        actions: { sessionActionToken: "sidecar-token", favorited: false },
        availability: {
          worktree: "available",
          plan: "not_checked",
          replay: "available",
          nativeResume: "available",
          currentBranch: "main",
        },
      },
    },
  }));
  const precondition = preconditionFromDetailView(readyDetail);
  assert.deepEqual(precondition, {
    id: "s-1",
    createdAt: CREATED,
    organizationRevision: "7",
    state: "closed",
    token: formatActionPreconditionToken({
      id: "s-1",
      createdAt: CREATED,
      organizationRevision: "7",
      state: "closed",
    }),
  });
});

test("PagedSessionsView virtualizes 200 loaded rows with accurate ARIA setsize/posinset and option-only listbox children", () => {
  const historyRows = Array.from({ length: 200 }, (_, idx) => summary(`hist-${idx}`, "closed"));
  const html = renderView(snapshot({
    live: [liveRow("live-1"), liveRow("live-2")],
    history: { rows: historyRows, status: "ready", generation: "9", hasEarlier: false, hasMore: true },
  }));
  const renderedOptions = html.match(/role="option"/g) ?? [];
  // viewportHeight=240 / rowHeight=48 = 5 visible + overscan 2 = 7 rendered options out of 202 total
  assert.equal(renderedOptions.length, 7);
  assert.doesNotMatch(html, /role="presentation"/);
  assert.match(html, /aria-setsize="202"[^>]*aria-posinset="1"/);
  assert.match(html, /aria-setsize="202"[^>]*aria-posinset="7"/);
  assert.match(html, /data-testid="paged-active-count"[^>]*>Active: 2</);
  assert.match(html, /data-testid="paged-load-older"/);
  assert.match(html, /data-testid="paged-partial-indicator"/);
});

test("PagedSessionsView preserves active count on archived filter and never portrays storage errors or loading as empty", () => {
  const unavailableHtml = renderView(snapshot({
    source: "rest",
    live: [liveRow("live-1"), liveRow("live-2")],
    query: { state: "archived" },
    history: {
      rows: [],
      status: "unavailable",
      errorReason: "history_unavailable",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.match(unavailableHtml, /data-testid="paged-active-count"[^>]*>Active: 2</);
  assert.match(unavailableHtml, /role="alert"[^>]*data-testid="paged-history-notice"/);
  assert.match(unavailableHtml, /data-testid="paged-retry-history"/);
  assert.doesNotMatch(unavailableHtml, /data-testid="paged-empty"/);

  const loadingHtml = renderView(snapshot({
    source: "connecting",
    live: [],
    history: { rows: [], status: "loading", hasEarlier: false, hasMore: false },
  }));
  assert.match(loadingHtml, /aria-busy="true"/);
  assert.match(loadingHtml, /data-testid="paged-loading"/);
  assert.doesNotMatch(loadingHtml, /data-testid="paged-empty"/);
});

test("PagedSessionsView renders off-page recorded facts separately from drifted branch and disables resume when missing", () => {
  const html = renderView(snapshot({
    selection: {
      id: "off-page-9",
      createdAt: CREATED,
      status: "ready",
      detail: {
        document: {
          id: "off-page-9",
          createdAt: CREATED,
          metadataRevision: "2",
          repoRoot: "/work/repo",
          branch: "feat/old-branch",
          cwd: "/work/repo-wt",
          harnessId: "codex",
          modelId: "gpt-5",
          summary: "Original historical summary",
          terminalOutcome: "ended",
          lastActivity: "2026-01-01T00:05:00Z",
          resume: { harnessSessionId: "native-9" },
        },
        recorded: {
          repository: "/work/repo",
          branch: "feat/old-branch",
          worktreeRoot: "/work/repo-wt",
          harness: "codex",
          model: "gpt-5",
          summary: "Original historical summary",
          outcome: "ended",
          createdAt: CREATED,
          lastActivityAt: "2026-01-01T00:05:00Z",
          nativeId: "native-9",
        },
        organization: { state: "closed", revision: "2" },
        actions: { sessionActionToken: "sidecar-token", favorited: false },
        availability: {
          worktree: "missing",
          plan: "unavailable",
          replay: "available",
          nativeResume: "missing",
          currentBranch: "main",
        },
      },
    },
    lastMutationError: {
      id: "off-page-9",
      createdAt: CREATED,
      operation: "archive",
      notice: {
        category: "busy",
        retryable: true,
        reasonCode: "storage_busy",
        message: "Storage is temporarily busy. Try again shortly.",
      },
    },
  }));

  assert.match(html, /data-testid="paged-detail-ready"[^>]*data-off-page="true"/);
  assert.match(html, /data-testid="paged-detail-off-page"/);
  assert.match(html, /data-testid="paged-recorded-branch"[^>]*>feat\/old-branch</);
  assert.match(html, /data-testid="paged-current-branch"[^>]*>main</);
  assert.match(html, /data-testid="paged-branch-drifted"/);
  assert.match(html, /data-resource="worktree"[^>]*data-availability="missing"/);
  assert.match(html, /data-resource="nativeResume"[^>]*data-availability="missing"/);
  assert.match(html, /<button[^>]*data-testid="paged-action-resume"[^>]*disabled=""/);
  assert.match(html, /data-testid="paged-action-archive"/);
  assert.match(html, /data-testid="paged-action-delete"/);
  assert.match(html, /data-testid="paged-mutation-error"/);
  assert.match(html, /data-testid="paged-dismiss-mutation-error"/);
});

test("PagedSessionsView disables unsafe mutations in unknown/active states and when transport cannot mutate", () => {
  const readySelection = state => ({
    id: `sess-${state}`,
    createdAt: CREATED,
    status: "ready",
    detail: {
      document: { id: `sess-${state}`, createdAt: CREATED, metadataRevision: "3" },
      organization: { state, revision: "3" },
      actions: { sessionActionToken: "sidecar-token", favorited: false },
      availability: {
        worktree: "available",
        plan: "not_checked",
        replay: "available",
        nativeResume: "available",
        currentBranch: "main",
      },
    },
  });

  for (const state of ["unknown", "active"]) {
    const html = renderView(snapshot({ selection: readySelection(state) }), {
      canRunAction: true,
      canRunResume: true,
    });
    assert.match(html, /<button[^>]*data-testid="paged-action-archive"[^>]*disabled=""/);
    assert.match(html, /<button[^>]*data-testid="paged-action-delete"[^>]*disabled=""/);
    assert.match(html, /<button[^>]*data-testid="paged-action-resume"[^>]*disabled=""/);
  }

  const disconnectedHtml = renderView(snapshot({ selection: readySelection("closed") }), {
    canRunAction: false,
    canRunResume: false,
  });
  assert.match(disconnectedHtml, /<button[^>]*data-testid="paged-action-archive"[^>]*disabled=""/);
  assert.match(disconnectedHtml, /<button[^>]*data-testid="paged-action-delete"[^>]*disabled=""/);
  assert.match(disconnectedHtml, /<button[^>]*data-testid="paged-action-resume"[^>]*disabled=""/);

  const actionOnlyHtml = renderView(snapshot({ selection: readySelection("closed") }), {
    canRunAction: true,
    canRunResume: false,
  });
  assert.doesNotMatch(actionOnlyHtml, /<button[^>]*data-testid="paged-action-archive"[^>]*disabled=""/);
  assert.match(actionOnlyHtml, /<button[^>]*data-testid="paged-action-resume"[^>]*disabled=""/);

  const untokened = readySelection("closed");
  untokened.detail.actions.sessionActionToken = null;
  const untokenedHtml = renderView(snapshot({ selection: untokened }), { canRunAction: true, canRunResume: true });
  assert.match(untokenedHtml, /<button[^>]*data-testid="paged-action-archive"[^>]*disabled=""/);
  assert.match(untokenedHtml, /<button[^>]*data-testid="paged-action-delete"[^>]*disabled=""/);

  const archivedHtml = renderView(snapshot({ selection: readySelection("archived") }), {
    canRunAction: true,
    canRunResume: true,
  });
  assert.match(archivedHtml, /data-testid="paged-action-restore"/);
  assert.doesNotMatch(archivedHtml, /data-testid="paged-action-archive"/);
  assert.match(archivedHtml, /<button[^>]*data-testid="paged-action-resume"[^>]*disabled=""/);

  const unavailableDetailHtml = renderView(snapshot({
    selection: {
      id: "broken-1",
      createdAt: CREATED,
      status: "unavailable",
      errorReason: "session_detail_unavailable",
    },
  }));
  assert.match(unavailableDetailHtml, /data-testid="paged-detail-unavailable"/);
  assert.match(unavailableDetailHtml, /role="alert"/);
  assert.match(unavailableDetailHtml, /data-testid="paged-retry-detail"/);
});
