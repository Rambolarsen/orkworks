import assert from "node:assert/strict";
import test from "node:test";
import type { PagedSessionsSnapshot } from "../src/pagedSessionsController.ts";
import {
  classifyPagedStorageError,
  type DetailAvailability,
  type LiveSummary,
  type RecordedFacts,
  type SessionDetail,
  type SessionSummary,
} from "../src/pagedSessionWire.ts";
import {
  projectPagedSessionsList,
  projectSelectedSessionDetail,
  resolveKeyboardNavigationTarget,
} from "../src/pagedSessionsViewModel.ts";

const CREATED = "2026-01-01T00:00:00Z";

function summary(id: string, state: SessionSummary["state"] = "closed", createdAt = CREATED): SessionSummary {
  return {
    id,
    createdAt,
    revision: "1",
    organizationRevision: "1",
    state,
    recency: 1000,
    title: `Session ${id}`,
    summary: `Summary ${id}`,
    repository: "/work/repo",
    branch: "main",
    harness: "codex",
    model: "gpt-5",
    nativeId: `native-${id}`,
    previewTruncated: false,
  };
}

function liveRow(id: string, createdAt = CREATED): LiveSummary {
  return { ...summary(id, "active", createdAt), lifecyclePhase: "active" };
}

function detail(
  id: string,
  availability: DetailAvailability,
  recorded?: RecordedFacts,
  state: SessionSummary["state"] = "closed",
): SessionDetail {
  return {
    document: {
      id,
      createdAt: CREATED,
      metadataRevision: "2",
      repoRoot: "/work/repo",
      branch: "recorded-branch",
      cwd: "/work/repo",
      harnessId: "codex",
      modelId: "gpt-5",
      summary: "Persisted summary",
      terminalOutcome: "ended",
      lastActivity: "2026-01-01T00:05:00Z",
      resume: { harnessSessionId: "codex-native-1" },
    },
    ...(recorded ? { recorded } : {}),
    organization: { state, revision: "2" },
    availability,
  };
}

function baseSnapshot(overrides: Partial<PagedSessionsSnapshot> = {}): PagedSessionsSnapshot {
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

test("list view preserves active awareness across filters and keeps list resume status unverified", () => {
  const allView = projectPagedSessionsList(baseSnapshot());
  assert.equal(allView.activeSummary.totalLiveCount, 1);
  assert.deepEqual(allView.visibleRows.map(row => row.summary.id), ["live-1", "closed-1"]);
  assert.equal(allView.visibleRows[0].isLive, true);
  assert.equal(allView.visibleRows[1].isLive, false);
  assert.ok(allView.visibleRows.every(row => row.resumeAvailability === "unverified"));
  assert.equal(allView.isEmpty, false);
  assert.equal(allView.isPartial, false);
  assert.equal(allView.isReconnecting, false);

  const archivedView = projectPagedSessionsList(baseSnapshot({
    query: { state: "archived" },
    history: {
      rows: [summary("arch-1", "archived")],
      status: "ready",
      generation: "5",
      hasEarlier: false,
      hasMore: true,
    },
  }));
  assert.equal(archivedView.activeSummary.totalLiveCount, 1);
  assert.deepEqual(archivedView.visibleRows.map(row => row.summary.id), ["arch-1"]);
  assert.equal(archivedView.isPartial, true);
  assert.equal(archivedView.canLoadOlder, true);

  const activeOnlyView = projectPagedSessionsList(baseSnapshot({
    query: { state: "active" },
  }));
  assert.deepEqual(activeOnlyView.visibleRows.map(row => row.summary.id), ["live-1"]);
  assert.equal(activeOnlyView.canLoadOlder, false);
});

test("list view never portrays loading, invalid-query, or unavailable storage as empty history", () => {
  const unavailable = projectPagedSessionsList(baseSnapshot({
    live: [],
    history: {
      rows: [],
      status: "unavailable",
      errorReason: "history_unavailable",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(unavailable.isEmpty, false);
  assert.equal(unavailable.canRetryHistory, true);
  assert.equal(unavailable.historyNotice?.category, "unavailable");
  assert.equal(unavailable.historyNotice?.retryable, true);

  const invalidQuery = projectPagedSessionsList(baseSnapshot({
    live: [],
    history: {
      rows: [],
      status: "invalid-query",
      errorReason: "invalid_history_query",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(invalidQuery.isEmpty, false);
  assert.equal(invalidQuery.canRetryHistory, false);
  assert.equal(invalidQuery.historyNotice?.category, "invalid-query");
  assert.equal(invalidQuery.historyNotice?.retryable, false);

  const loading = projectPagedSessionsList(baseSnapshot({
    live: [],
    history: {
      rows: [],
      status: "loading",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(loading.isEmpty, false);
  assert.equal(loading.isLoading, true);

  const disconnectedWithCachedRows = projectPagedSessionsList(baseSnapshot({
    source: "unavailable",
    history: {
      rows: [summary("cached-1", "closed")],
      status: "unavailable",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(disconnectedWithCachedRows.isEmpty, false);
  assert.equal(disconnectedWithCachedRows.isPartial, true);
  assert.equal(disconnectedWithCachedRows.isReconnecting, true);

  const trulyEmpty = projectPagedSessionsList(baseSnapshot({
    live: [],
    history: {
      rows: [],
      status: "ready",
      generation: "5",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(trulyEmpty.isEmpty, true);
  assert.equal(trulyEmpty.historyNotice, null);

  // Healthy REST fallback with empty ready history is empty and reconnecting, not partial.
  const restEmpty = projectPagedSessionsList(baseSnapshot({
    source: "rest",
    live: [],
    history: {
      rows: [],
      status: "ready",
      generation: "5",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(restEmpty.isEmpty, true);
  assert.equal(restEmpty.isPartial, false);
  assert.equal(restEmpty.isReconnecting, true);

  // Under query.state === "active" with unavailable source (with or without cached live rows),
  // isPartial and canRetryHistory stay false while isReconnecting and historyNotice remain active.
  const activeDisconnected = projectPagedSessionsList(baseSnapshot({
    source: "unavailable",
    live: [liveRow("live-cached")],
    query: { state: "active" },
    history: {
      rows: [],
      status: "unavailable",
      hasEarlier: true,
      hasMore: true,
    },
  }));
  assert.equal(activeDisconnected.isEmpty, false);
  assert.equal(activeDisconnected.isPartial, false);
  assert.equal(activeDisconnected.canRetryHistory, false);
  assert.equal(activeDisconnected.isReconnecting, true);
  assert.equal(activeDisconnected.historyNotice?.category, "unavailable");
});

test("selected detail separates recorded facts from current availability and maps all five resume states", () => {
  const recorded: RecordedFacts = {
    repository: "/work/repo",
    branch: "recorded-branch",
    worktreeRoot: "/work/repo-wt",
    harness: "codex",
    model: "gpt-5",
    summary: "Finished task",
    outcome: "ended",
    createdAt: CREATED,
    lastActivityAt: "2026-01-01T00:05:00Z",
    nativeId: "codex-native-1",
  };

  const drifted = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "off-page-1",
      createdAt: CREATED,
      status: "ready",
      detail: detail(
        "off-page-1",
        {
          worktree: "available",
          plan: "missing",
          replay: "available",
          nativeResume: "available",
          currentBranch: "current-branch",
        },
        recorded,
      ),
    },
  }));
  assert.equal(drifted?.status, "ready");
  if (drifted?.status === "ready") {
    assert.equal(drifted.isOffPage, true);
    assert.equal(drifted.recorded.branch, "recorded-branch");
    assert.equal(drifted.currentBranch, "current-branch");
    assert.equal(drifted.branchDrifted, true);
    assert.equal(drifted.resources.worktree.actionable, true);
    assert.equal(drifted.resources.plan.actionable, false);
    assert.equal(drifted.resources.replay.actionable, true);
    assert.equal(drifted.resources.nativeResume.verified, true);
    assert.equal(drifted.resources.nativeResume.canAttemptResume, true);
  }

  const matrix: Array<[DetailAvailability["nativeResume"], boolean, boolean]> = [
    ["available", true, true],
    ["not_checked", false, true],
    ["missing", false, false],
    ["unavailable", false, false],
    ["unsupported", false, false],
  ];
  for (const [nativeResume, verified, canAttemptResume] of matrix) {
    const view = projectSelectedSessionDetail(baseSnapshot({
      selection: {
        id: "closed-1",
        createdAt: CREATED,
        status: "ready",
        detail: detail(
          "closed-1",
          {
            worktree: "missing",
            plan: "unavailable",
            replay: "missing",
            nativeResume,
          },
          recorded,
        ),
      },
    }));
    assert.equal(view?.status, "ready");
    if (view?.status === "ready") {
      assert.equal(view.isOffPage, false);
      assert.equal(view.recorded.repository, "/work/repo");
      assert.equal(view.recorded.branch, "recorded-branch");
      assert.equal(view.branchDrifted, false);
      assert.equal(view.resources.worktree.actionable, false);
      assert.equal(view.resources.nativeResume.verified, verified, nativeResume);
      assert.equal(view.resources.nativeResume.canAttemptResume, canAttemptResume, nativeResume);
    }
  }
});

test("selected detail surfaces typed storage errors and falls back to document fields when recorded is omitted", () => {
  const tooLarge = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "big-1",
      createdAt: CREATED,
      status: "unavailable",
      errorReason: "session_detail_too_large",
    },
  }));
  assert.equal(tooLarge?.status, "unavailable");
  if (tooLarge?.status === "unavailable") {
    assert.equal(tooLarge.notice.category, "too-large");
    assert.equal(tooLarge.canRetry, false);
  }

  const unavailable = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "down-1",
      createdAt: CREATED,
      status: "unavailable",
      errorReason: "session_detail_unavailable",
    },
  }));
  assert.equal(unavailable?.status, "unavailable");
  if (unavailable?.status === "unavailable") {
    assert.equal(unavailable.notice.category, "unavailable");
    assert.equal(unavailable.canRetry, true);
  }

  const invalidId = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "bad-id",
      createdAt: CREATED,
      status: "unavailable",
      errorReason: "invalid_session_id",
    },
  }));
  assert.equal(invalidId?.status, "unavailable");
  if (invalidId?.status === "unavailable") {
    assert.equal(invalidId.notice.category, "invalid-query");
    assert.equal(invalidId.canRetry, false);
    assert.match(invalidId.notice.message, /session identifier/i);
  }

  const legacyDetail = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "closed-1",
      createdAt: CREATED,
      status: "ready",
      detail: {
        document: {
          id: "closed-1",
          createdAt: CREATED,
          metadataRevision: "2",
          repoRoot: "/work/repo",
          branch: "recorded-branch",
          cwd: "/work/cwd-fallback",
          worktreeBinding: { root: "/work/wt-root", commonDir: "/work/repo/.git" },
          harnessId: "codex",
          modelId: "gpt-5",
          summary: "",
          status: "killed",
          lastActivity: "2026-01-01T00:05:00Z",
          resume: { harnessSessionId: "codex-native-1" },
        },
        organization: { state: "closed", revision: "2" },
        actions: { sessionActionToken: "sidecar-token", favorited: false },
        availability: {
          worktree: "not_checked",
          plan: "not_checked",
          replay: "not_checked",
          nativeResume: "not_checked",
        },
      },
    },
  }));
  assert.equal(legacyDetail?.status, "ready");
  if (legacyDetail?.status === "ready") {
    assert.equal(legacyDetail.recorded.repository, "/work/repo");
    assert.equal(legacyDetail.recorded.branch, "recorded-branch");
    assert.equal(legacyDetail.recorded.worktreeRoot, "/work/wt-root");
    assert.equal(legacyDetail.recorded.summary, "");
    assert.equal(legacyDetail.recorded.outcome, "killed");
    assert.equal(legacyDetail.recorded.harness, "codex");
    assert.equal(legacyDetail.recorded.nativeId, "codex-native-1");
  }

  // Same ID with a different createdAt is treated as off-page (not matching the loaded row).
  const differentCreation = projectSelectedSessionDetail(baseSnapshot({
    selection: {
      id: "closed-1",
      createdAt: "2025-12-31T23:59:59Z",
      status: "ready",
      detail: {
        ...detail("closed-1", {
          worktree: "not_checked",
          plan: "not_checked",
          replay: "not_checked",
          nativeResume: "not_checked",
        }),
        document: {
          ...detail("closed-1", {
            worktree: "not_checked",
            plan: "not_checked",
            replay: "not_checked",
            nativeResume: "not_checked",
          }).document,
          createdAt: "2025-12-31T23:59:59Z",
        },
      },
    },
  }));
  assert.equal(differentCreation?.status, "ready");
  if (differentCreation?.status === "ready") {
    assert.equal(differentCreation.isOffPage, true);
  }
});

test("storage error classifier distinguishes conflict, busy, disk-full, corrupt, too-large, and unavailable", () => {
  assert.equal(classifyPagedStorageError({ status: 409, reasonCode: "conflict" }).category, "conflict");
  assert.equal(classifyPagedStorageError({ status: 507, reasonCode: "disk_full" }).category, "disk-full");
  assert.equal(classifyPagedStorageError({ status: 503, reasonCode: "storage_busy" }).category, "busy");
  assert.equal(classifyPagedStorageError({ status: 503, reasonCode: "storage_corrupt" }).category, "corrupt");
  assert.equal(classifyPagedStorageError({ status: 503, reasonCode: "storage_corrupt" }).retryable, false);
  assert.equal(classifyPagedStorageError({ status: 413, reasonCode: "session_detail_too_large" }).category, "too-large");
  assert.equal(classifyPagedStorageError(new Error("network timeout")).category, "unavailable");
  assert.equal(classifyPagedStorageError(new Error("network timeout")).retryable, true);
});

test("keyboard navigation moves deterministically across visible rows without mutating selection", () => {
  const view = projectPagedSessionsList(baseSnapshot({
    live: [liveRow("live-1")],
    history: {
      rows: [summary("closed-1"), summary("closed-2")],
      status: "ready",
      generation: "5",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, null, "next"), { id: "live-1", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "live-1", "next"), { id: "closed-1", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "closed-2", "next"), { id: "closed-2", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "closed-2", "prev"), { id: "closed-1", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "off-page-id", "next"), { id: "live-1", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "off-page-id", "prev"), { id: "closed-2", createdAt: CREATED });
  assert.deepEqual(
    resolveKeyboardNavigationTarget(view.visibleRows, { id: "live-1", createdAt: "2025-12-31T00:00:00Z" }, "next"),
    { id: "live-1", createdAt: CREATED },
  );
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "closed-1", "first"), { id: "live-1", createdAt: CREATED });
  assert.deepEqual(resolveKeyboardNavigationTarget(view.visibleRows, "live-1", "last"), { id: "closed-2", createdAt: CREATED });
  assert.equal(resolveKeyboardNavigationTarget([], "live-1", "next"), null);
});

test("storage error classifier and list projection surface non-retryable 426 upgrade-required and 409 protocol-mismatch notices", () => {
  const upgradeNotice = classifyPagedStorageError({
    status: 426,
    reasonCode: "session_read_protocol_upgrade_required",
  });
  assert.equal(upgradeNotice.category, "upgrade-required");
  assert.equal(upgradeNotice.retryable, false);

  const mismatchNotice = classifyPagedStorageError({
    status: 409,
    reasonCode: "session_read_protocol_mismatch",
  });
  assert.equal(mismatchNotice.category, "protocol-mismatch");
  assert.equal(mismatchNotice.retryable, false);

  // Generic 409 remains a retryable conflict.
  const conflictNotice = classifyPagedStorageError({ status: 409, reasonCode: "conflict" });
  assert.equal(conflictNotice.category, "conflict");
  assert.equal(conflictNotice.retryable, true);

  const view = projectPagedSessionsList(baseSnapshot({
    source: "protocol-error",
    protocolError: {
      kind: "upgrade-required",
      reasonCode: "session_read_protocol_upgrade_required",
      requiredProtocol: 2,
      supportedProtocols: [2],
      upgradeHeader: "orkworks-session-read/2",
    },
    history: {
      rows: [],
      status: "unavailable",
      hasEarlier: false,
      hasMore: false,
    },
  }));
  assert.equal(view.isReconnecting, false);
  assert.equal(view.isLoading, false);
  assert.equal(view.isEmpty, false);
  assert.equal(view.canRetryHistory, false);
  assert.equal(view.canLoadOlder, false);
  assert.equal(view.historyNotice?.category, "upgrade-required");
  assert.equal(view.historyNotice?.retryable, false);

  const detailView = projectSelectedSessionDetail(baseSnapshot({
    source: "protocol-error",
    protocolError: {
      kind: "protocol-mismatch",
      reasonCode: "session_read_protocol_mismatch",
      storageFormat: 1,
      supportedProtocols: [1],
    },
    selection: { id: "closed-1", createdAt: CREATED, status: "unavailable" },
  }));
  assert.equal(detailView?.status, "unavailable");
  if (detailView?.status === "unavailable") {
    assert.equal(detailView.notice.category, "protocol-mismatch");
    assert.equal(detailView.canRetry, false);
  }
});
