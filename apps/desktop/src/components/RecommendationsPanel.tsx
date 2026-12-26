import type { KnownSessionIds } from "../applicationShellHelpers.ts";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Settings } from "lucide-react";
import { getAdviceRecommendationInbox } from "../adviceApi.ts";
import {
  ApiError,
  dismissTaskmasterRecommendation,
  getAdviceRecommendation as getTaskmasterRecommendation,
  type ObservationDiagnostic,
  type RecommendationInboxResponse,
  type WorkflowRecommendation,
} from "../api.ts";
import {
  cancelBrainAnalysis,
  focusBrainAnalysis,
  getBrainAnalysis,
  runBrainAnalysis,
  type BrainAnalysisStatus,
} from "../brainAnalysisApi.ts";
import { brainPrivacyBlockedNotice } from "../labels.ts";
import {
  ACTIVE_STATUSES,
  emptyTabMessage,
  historyBadgeCount as computeHistoryBadgeCount,
  indexActiveRecommendationsByConcept,
  mergeUniqueById,
  resolveFocusedRecommendation,
  tabForOrigin,
  type PanelTab,
} from "../recommendationsPresentation.ts";
import { recommendationOrigin } from "../taskmaster.ts";
import { useActionsRecommendations, type ActionsRecommendationSnapshot } from "../useActionsRecommendations.ts";
import BrainReadinessCard from "./BrainReadinessCard";
import EmptyState from "./EmptyState";
import RecommendationCard, { DiagnosticList } from "./RecommendationCard";

export interface RecommendationsPanelProps {
  recommendationSource?: ActionsRecommendationSnapshot;
  hasWorkspace: boolean;
  workspacePath: string | null;
  taskmasterReady: boolean;
  canFixWithAi: boolean;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: KnownSessionIds;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onDraftInNewSession?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup?: (recommendation: WorkflowRecommendation) => void | PromiseLike<unknown>;
  focusedRecommendationId?: string | null;
  expandedRecommendationId?: string | null;
  onOpenRecommendation?: (id: string) => void;
  onToggleRecommendation?: (id: string) => void;
  focusRecommendationId?: string | null;
  onRecommendationFocusHandled?: (id: string) => void;
  onOpenSettings?: () => void;
  onOpenPrivacySettings?: () => void;
}

const POLL_RUNNING_MS = 2_500;
const ELAPSED_TICK_MS = 1_000;

interface LoadedInboxBatch {
  mergedActive: WorkflowRecommendation[];
  fetchedHistory: WorkflowRecommendation[] | null;
  fetchedHistoryWindow: RecommendationInboxResponse["historyWindow"] | undefined;
  nextHistoryTotal: number | null;
  nextDiagnostics: ObservationDiagnostic[];
  usedLegacy: boolean;
}

function formatErrorMessage(cause: unknown, fallback: string): string {
  return cause instanceof Error ? cause.message : fallback;
}

function isMissingInboxRoute(cause: unknown): boolean {
  return cause instanceof ApiError && (cause.status === 404 || cause.status === 426);
}

function extractFocusCreatedRecommendationId(status: BrainAnalysisStatus): string | null {
  return status.run?.focusConceptId
    ? (status.run.publishedRecommendationIds?.[0] ?? null)
    : null;
}

async function fetchAdviceInboxBatch(
  baseUrl: string,
  workspacePath: string,
  fetchHistory: boolean,
  isCurrent: () => boolean,
): Promise<LoadedInboxBatch | null> {
  const toReview = await getAdviceRecommendationInbox(baseUrl, workspacePath, "to-review");
  if (!isCurrent()) return null;

  const extraCalls: Array<Promise<RecommendationInboxResponse>> = [];
  const fetchInProgress = toReview.totals.inProgress > 0;
  if (fetchInProgress) {
    extraCalls.push(getAdviceRecommendationInbox(baseUrl, workspacePath, "in-progress"));
  }
  if (fetchHistory) {
    extraCalls.push(getAdviceRecommendationInbox(baseUrl, workspacePath, "history"));
  }
  const extraResults = extraCalls.length > 0 ? await Promise.all(extraCalls) : [];
  if (!isCurrent()) return null;

  let idx = 0;
  const inProgressResp = fetchInProgress ? extraResults[idx++] : null;
  const historyResp = fetchHistory ? extraResults[idx++] : null;

  return {
    mergedActive: mergeUniqueById([
      ...toReview.recommendations,
      ...(inProgressResp?.recommendations ?? []),
    ]),
    fetchedHistory: historyResp ? historyResp.recommendations : null,
    fetchedHistoryWindow: historyResp?.historyWindow,
    nextHistoryTotal: historyResp ? historyResp.totals.history : toReview.totals.history,
    nextDiagnostics: toReview.diagnostics,
    usedLegacy: false,
  };
}

async function loadRecommendationBatch({
  baseUrl,
  workspacePath,
  fetchHistory,
  afterPending,
  isCurrent,
  refreshSourceList,
}: {
  baseUrl: string;
  workspacePath: string;
  fetchHistory: boolean;
  afterPending: boolean;
  isCurrent: () => boolean;
  refreshSourceList: ActionsRecommendationSnapshot["refresh"];
}): Promise<LoadedInboxBatch | null> {
  try {
    return await fetchAdviceInboxBatch(baseUrl, workspacePath, fetchHistory, isCurrent);
  } catch (cause) {
    if (!isMissingInboxRoute(cause)) throw cause;
    const fallback = await refreshSourceList(afterPending);
    if (!isCurrent()) return null;
    return {
      mergedActive: mergeUniqueById(
        fallback.recommendations.filter((item) => ACTIVE_STATUSES.has(item.status)),
      ),
      fetchedHistory: null,
      fetchedHistoryWindow: undefined,
      nextHistoryTotal: null,
      nextDiagnostics: fallback.diagnostics,
      usedLegacy: true,
    };
  }
}

function RecommendationsPanel({
  recommendationSource,
  hasWorkspace,
  workspacePath,
  taskmasterReady,
  canFixWithAi,
  onSelectSession,
  knownSessionIds,
  onFixWithAi,
  onDraftInNewSession,
  focusedRecommendationId,
  expandedRecommendationId: controlledExpandedId,
  onOpenRecommendation,
  onToggleRecommendation,
  focusRecommendationId,
  onRecommendationFocusHandled,
  onOpenSettings,
  onOpenPrivacySettings,
}: Readonly<RecommendationsPanelProps>) {
  const ownSource = useActionsRecommendations(
    workspacePath ?? "",
    !recommendationSource && hasWorkspace && taskmasterReady,
    workspacePath ?? "",
  );
  const source = recommendationSource ?? ownSource;
  const refreshSourceList = source.refresh;

  const [localExpandedId, setLocalExpandedId] = useState<string | null>(null);
  const expandedRecommendationId = onToggleRecommendation
    ? (controlledExpandedId ?? null)
    : localExpandedId;
  const toggleRecommendation = useCallback(
    (id: string) => {
      if (onToggleRecommendation) {
        onToggleRecommendation(id);
      } else {
        setLocalExpandedId((current) => (current === id ? null : id));
      }
    },
    [onToggleRecommendation],
  );

  const [activeTab, setActiveTab] = useState<PanelTab>("analysis");
  const activeTabRef = useRef<PanelTab>(activeTab);
  activeTabRef.current = activeTab;

  const [brainStatus, setBrainStatus] = useState<BrainAnalysisStatus | null>(null);
  const [brainLoading, setBrainLoading] = useState(false);
  const [brainLoadError, setBrainLoadError] = useState<string>();
  const [brainActionError, setBrainActionError] = useState<string>();
  const [startingRun, setStartingRun] = useState(false);
  const [startingFocusConceptId, setStartingFocusConceptId] = useState<string | null>(null);
  const [cancellingRun, setCancellingRun] = useState(false);
  const [selectedSnapshotId, setSelectedSnapshotId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const [activeRecommendations, setActiveRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [historyRecommendations, setHistoryRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [historyTotal, setHistoryTotal] = useState<number>(0);
  const [historyWindow, setHistoryWindow] = useState<RecommendationInboxResponse["historyWindow"]>(null);
  const [historyLoaded, setHistoryLoaded] = useState(false);
  const [diagnostics, setDiagnostics] = useState<ObservationDiagnostic[]>([]);
  const [listLoaded, setListLoaded] = useState(false);
  const [listRefreshing, setListRefreshing] = useState(false);
  const [listError, setListError] = useState<string>();
  const [legacyInbox, setLegacyInbox] = useState(false);
  const [evidenceRevision, setEvidenceRevision] = useState(0);

  const [dismissing, setDismissing] = useState<string>();
  const [dismissErrors, setDismissErrors] = useState<Record<string, string>>({});

  const mountedRef = useRef(true);
  const workspacePathRef = useRef(workspacePath);
  workspacePathRef.current = workspacePath;
  const workspaceScopeRef = useRef(source.scope);
  workspaceScopeRef.current = source.scope;
  const workspaceGenerationRef = useRef(0);
  const brainGenerationRef = useRef(0);
  const refreshGenerationRef = useRef(0);
  const prevRunStateRef = useRef<string | null>(null);
  const attemptedFocusFetchRef = useRef<string | null>(null);
  const trackedScopeRef = useRef<{ path: string | null; scope: string }>({
    path: workspacePath,
    scope: source.scope,
  });

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      ++workspaceGenerationRef.current;
      ++brainGenerationRef.current;
      ++refreshGenerationRef.current;
    };
  }, []);

  const captureWorkspaceGuard = useCallback(() => {
    const generation = workspaceGenerationRef.current;
    const expectedPath = workspacePathRef.current;
    const expectedScope = workspaceScopeRef.current;
    return () =>
      mountedRef.current
      && generation === workspaceGenerationRef.current
      && workspacePathRef.current === expectedPath
      && workspaceScopeRef.current === expectedScope;
  }, []);

  function applyFetchedHistory(
    fetchedHistory: WorkflowRecommendation[] | null,
    fetchedHistoryWindow: RecommendationInboxResponse["historyWindow"] | undefined,
    terminalFocusedDetail: WorkflowRecommendation | null,
  ) {
    if (fetchedHistory !== null) {
      const combinedHistory = terminalFocusedDetail
        ? mergeUniqueById([terminalFocusedDetail, ...fetchedHistory])
        : fetchedHistory;
      setHistoryRecommendations(combinedHistory);
      setHistoryWindow(fetchedHistoryWindow ?? null);
      setHistoryLoaded(true);
      return;
    }
    setHistoryLoaded(false);
    if (terminalFocusedDetail) {
      setHistoryRecommendations((current) => mergeUniqueById([terminalFocusedDetail, ...current]));
    }
  }

  function applyRefreshMetadata(
    batch: LoadedInboxBatch,
    terminalFocusedDetail: WorkflowRecommendation | null,
    focusTab: PanelTab | null,
    generation: number,
  ) {
    if (focusTab) setActiveTab(focusTab);
    applyFetchedHistory(batch.fetchedHistory, batch.fetchedHistoryWindow, terminalFocusedDetail);
    if (batch.nextHistoryTotal !== null) {
      setHistoryTotal(batch.nextHistoryTotal);
    }
    setDiagnostics(batch.nextDiagnostics);
    setLegacyInbox(batch.usedLegacy);
    setListLoaded(true);
    setListRefreshing(false);
    setListError(undefined);
    setEvidenceRevision(generation);
  }

  const refreshRecommendations = useCallback(
    async ({
      afterPending = false,
      includeHistory = false,
    }: {
      afterPending?: boolean;
      includeHistory?: boolean;
    } = {}) => {
      if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
      const generation = ++refreshGenerationRef.current;
      const wsGuard = captureWorkspaceGuard();
      const isCurrent = () => wsGuard() && generation === refreshGenerationRef.current;

      setListRefreshing(true);
      setListError(undefined);

      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (!isCurrent()) return;

        const batch = await loadRecommendationBatch({
          baseUrl,
          workspacePath,
          fetchHistory: includeHistory || activeTabRef.current === "history",
          afterPending,
          isCurrent,
          refreshSourceList,
        });
        if (!batch || !isCurrent()) return;

        let mergedActive = batch.mergedActive;
        let terminalFocusedDetail: WorkflowRecommendation | null = null;
        let focusTab: PanelTab | null = null;
        if (focusedRecommendationId) {
          const resolved = await resolveFocusedRecommendation({
            focusedId: focusedRecommendationId,
            focusRequestId: focusRecommendationId,
            mergedActive,
            fetchedHistory: batch.fetchedHistory,
            fetchDetail: (id) => getTaskmasterRecommendation(baseUrl, id, workspacePath),
            originOf: recommendationOrigin,
          });
          if (!isCurrent()) return;
          mergedActive = resolved.mergedActive;
          terminalFocusedDetail = resolved.terminalDetail;
          focusTab = resolved.tab;
        }

        setActiveRecommendations(mergedActive);
        applyRefreshMetadata(batch, terminalFocusedDetail, focusTab, generation);
      } catch (cause) {
        if (!isCurrent()) return;
        setListRefreshing(false);
        setListError(formatErrorMessage(cause, "Couldn't load recommendations."));
      }
    },
    [
      hasWorkspace,
      taskmasterReady,
      workspacePath,
      captureWorkspaceGuard,
      refreshSourceList,
      focusedRecommendationId,
      focusRecommendationId,
    ],
  );

  const refreshRecommendationsRef = useRef(refreshRecommendations);
  refreshRecommendationsRef.current = refreshRecommendations;
  const onOpenRecommendationRef = useRef(onOpenRecommendation);
  onOpenRecommendationRef.current = onOpenRecommendation;

  function handleCompletedBrainRun(next: BrainAnalysisStatus) {
    void refreshRecommendationsRef.current({ afterPending: true });
    const createdId = extractFocusCreatedRecommendationId(next);
    if (!createdId) return;
    attemptedFocusFetchRef.current = createdId;
    setActiveTab("analysis");
    if (onOpenRecommendationRef.current) {
      onOpenRecommendationRef.current(createdId);
    } else {
      setLocalExpandedId(createdId);
    }
  }

  const refreshBrainStatus = useCallback(
    async (silent = false) => {
      if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
      const generation = ++brainGenerationRef.current;
      const wsGuard = captureWorkspaceGuard();
      const isCurrent = () => wsGuard() && generation === brainGenerationRef.current;

      if (!silent) setBrainLoading(true);
      try {
        const next = await getBrainAnalysis(workspacePath);
        if (!isCurrent()) return;
        const previousRunState = prevRunStateRef.current;
        const nextRunState = next.run?.state ?? null;
        prevRunStateRef.current = nextRunState;

        setBrainStatus(next);
        setBrainLoadError(undefined);
        setBrainLoading(false);
        setNowMs(Date.now());

        if (previousRunState === "running" && nextRunState === "succeeded") {
          handleCompletedBrainRun(next);
        }
      } catch (cause) {
        if (!isCurrent()) return;
        setBrainLoading(false);
        setBrainLoadError(formatErrorMessage(cause, "Couldn't load Brain analysis status."));
      }
    },
    [hasWorkspace, taskmasterReady, workspacePath, captureWorkspaceGuard],
  );

  // Reset all workspace-scoped state when workspace changes or disconnects
  useEffect(() => {
    const scopeChanged =
      trackedScopeRef.current.path !== workspacePath
      || trackedScopeRef.current.scope !== source.scope;
    if (!scopeChanged && hasWorkspace && taskmasterReady) return;

    trackedScopeRef.current = { path: workspacePath, scope: source.scope };
    ++workspaceGenerationRef.current;
    ++brainGenerationRef.current;
    ++refreshGenerationRef.current;
    prevRunStateRef.current = null;
    attemptedFocusFetchRef.current = null;

    setActiveTab("analysis");
    setSelectedSnapshotId(null);
    setBrainStatus(null);
    setBrainLoading(false);
    setBrainLoadError(undefined);
    setBrainActionError(undefined);
    setStartingRun(false);
    setStartingFocusConceptId(null);
    setCancellingRun(false);
    setActiveRecommendations([]);
    setHistoryRecommendations([]);
    setHistoryTotal(0);
    setHistoryWindow(null);
    setHistoryLoaded(false);
    setDiagnostics([]);
    setListLoaded(false);
    setListRefreshing(false);
    setListError(undefined);
    setLegacyInbox(false);
    setDismissing(undefined);
    setDismissErrors({});
  }, [workspacePath, source.scope, hasWorkspace, taskmasterReady]);

  // Initial load & refresh on source revision change
  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    void refreshBrainStatus(false);
    void refreshRecommendationsRef.current({ afterPending: false });
  }, [hasWorkspace, taskmasterReady, workspacePath, source.scope, source.revision, refreshBrainStatus]);

  // Refresh Brain availability when Taskmaster recommendation settings or privacy authority change
  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    const onRefresh = () => {
      void refreshBrainStatus(true);
    };
    window.addEventListener?.("orkworks:taskmaster-settings-saved", onRefresh);
    window.addEventListener?.("orkworks:privacy-authority-changed", onRefresh);
    return () => {
      window.removeEventListener?.("orkworks:taskmaster-settings-saved", onRefresh);
      window.removeEventListener?.("orkworks:privacy-authority-changed", onRefresh);
    };
  }, [hasWorkspace, taskmasterReady, workspacePath, refreshBrainStatus]);

  // Fast polling while a Brain analysis run is active
  const isRunning = brainStatus?.run?.state === "running" || startingRun;

  useEffect(() => {
    if (!isRunning || !hasWorkspace || !taskmasterReady || !workspacePath) return;
    const pollId = window.setInterval(() => {
      void refreshBrainStatus(true);
    }, POLL_RUNNING_MS);
    const tickId = window.setInterval(() => {
      setNowMs(Date.now());
    }, ELAPSED_TICK_MS);
    return () => {
      window.clearInterval(pollId);
      window.clearInterval(tickId);
    };
  }, [isRunning, hasWorkspace, taskmasterReady, workspacePath, refreshBrainStatus]);

  const selectTab = useCallback((tab: PanelTab) => {
    setActiveTab(tab);
  }, []);

  // Load full history whenever History tab becomes active (user click or programmatic deep-link switch)
  useEffect(() => {
    if (
      activeTab !== "history"
      || historyLoaded
      || legacyInbox
      || !hasWorkspace
      || !taskmasterReady
      || !workspacePath
    ) return;
    void refreshRecommendationsRef.current({ includeHistory: true });
  }, [activeTab, historyLoaded, legacyInbox, hasWorkspace, taskmasterReady, workspacePath]);

  // Switch tab or fetch unloaded deep-linked card when focusedRecommendationId / focusRecommendationId changes while mounted
  useEffect(() => {
    const targetId = focusRecommendationId ?? focusedRecommendationId;
    if (!targetId) {
      attemptedFocusFetchRef.current = null;
      return;
    }
    const activeMatch = activeRecommendations.find((item) => item.id === targetId);
    if (activeMatch) {
      if (focusRecommendationId === targetId) {
        setActiveTab(tabForOrigin(recommendationOrigin(activeMatch.dedupeKey)));
      }
      return;
    }
    if (historyRecommendations.some((item) => item.id === targetId)) {
      if (focusRecommendationId === targetId) {
        setActiveTab("history");
      }
      return;
    }
    if (
      listLoaded
      && hasWorkspace
      && taskmasterReady
      && workspacePath
      && attemptedFocusFetchRef.current !== targetId
    ) {
      attemptedFocusFetchRef.current = targetId;
      void refreshRecommendationsRef.current({ includeHistory: activeTabRef.current === "history" });
    }
  }, [
    focusRecommendationId,
    focusedRecommendationId,
    activeRecommendations,
    historyRecommendations,
    listLoaded,
    hasWorkspace,
    taskmasterReady,
    workspacePath,
  ]);

  const isUnavailable = Boolean(
    brainStatus && (!brainStatus.configured || Boolean(brainStatus.unavailableReason)),
  );
  const isPrivacyBlocked = Boolean(brainStatus?.privacyBlockedReason);
  const privacyNotice = useMemo(() => brainPrivacyBlockedNotice(brainStatus), [brainStatus]);

  async function handleAnalyze() {
    if (!hasWorkspace || !taskmasterReady || !workspacePath || isRunning || isUnavailable || isPrivacyBlocked) return;
    const isCurrent = captureWorkspaceGuard();
    setStartingRun(true);
    setStartingFocusConceptId(null);
    setBrainActionError(undefined);
    try {
      const admission = await runBrainAnalysis(workspacePath);
      if (!isCurrent()) return;
      if (admission.outcome === "blocked") {
        setStartingRun(false);
        await refreshBrainStatus(true);
        return;
      }
      if (admission.outcome === "unavailable") {
        setBrainActionError(admission.reason ?? "Brain analysis is unavailable.");
        setStartingRun(false);
        return;
      }
      prevRunStateRef.current = "running";
      setActiveTab("analysis");
      await refreshBrainStatus(true);
    } catch (cause) {
      if (!isCurrent()) return;
      setBrainActionError(cause instanceof Error ? cause.message : "Couldn't start Brain analysis.");
    } finally {
      if (isCurrent()) setStartingRun(false);
    }
  }

  async function handleCreateRecommendationFromNextStep(snapshotId: string, conceptId: string) {
    if (!hasWorkspace || !taskmasterReady || !workspacePath || isRunning || isUnavailable || isPrivacyBlocked) return;
    const isCurrent = captureWorkspaceGuard();
    setStartingRun(true);
    setStartingFocusConceptId(conceptId);
    setBrainActionError(undefined);
    try {
      const admission = await focusBrainAnalysis(workspacePath, { snapshotId, conceptId });
      if (!isCurrent()) return;
      if (admission.outcome === "blocked") {
        setStartingRun(false);
        setStartingFocusConceptId(null);
        await refreshBrainStatus(true);
        return;
      }
      if (admission.outcome === "unavailable") {
        setBrainActionError(admission.reason ?? "Brain analysis is unavailable.");
        setStartingRun(false);
        setStartingFocusConceptId(null);
        return;
      }
      prevRunStateRef.current = "running";
      await refreshBrainStatus(true);
    } catch (cause) {
      if (!isCurrent()) return;
      setBrainActionError(cause instanceof Error ? cause.message : "Couldn't start focused Brain analysis.");
    } finally {
      if (isCurrent()) {
        setStartingRun(false);
        setStartingFocusConceptId(null);
      }
    }
  }

  async function handleCancel() {
    if (
      !hasWorkspace
      || !taskmasterReady
      || !workspacePath
      || cancellingRun
      || startingRun
      || brainStatus?.run?.state !== "running"
    ) return;
    const isCurrent = captureWorkspaceGuard();
    setCancellingRun(true);
    setBrainActionError(undefined);
    try {
      await cancelBrainAnalysis(workspacePath);
      if (!isCurrent()) return;
      await refreshBrainStatus(true);
    } catch (cause) {
      if (!isCurrent()) return;
      setBrainActionError(cause instanceof Error ? cause.message : "Couldn't cancel Brain analysis.");
    } finally {
      if (isCurrent()) setCancellingRun(false);
    }
  }

  async function handleDismiss(id: string) {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    const isCurrent = captureWorkspaceGuard();
    setDismissing(id);
    setDismissErrors((current) => ({ ...current, [id]: "" }));
    try {
      await dismissTaskmasterRecommendation(id, undefined, workspacePath);
      if (!isCurrent()) return;
      await refreshRecommendationsRef.current({
        afterPending: true,
        includeHistory: historyLoaded || activeTabRef.current === "history",
      });
    } catch (cause) {
      if (!isCurrent()) return;
      setDismissErrors((current) => ({
        ...current,
        [id]: cause instanceof Error ? cause.message : "Couldn't dismiss recommendation.",
      }));
    } finally {
      if (isCurrent()) setDismissing((current) => (current === id ? undefined : current));
    }
  }

  const analysisItems = useMemo(
    () =>
      activeRecommendations.filter((item) => {
        const origin = recommendationOrigin(item.dedupeKey);
        return origin === "analysis" || (origin === null && item.id === focusedRecommendationId);
      }),
    [activeRecommendations, focusedRecommendationId],
  );

  const linkedRecommendationsByConcept = useMemo(
    () => (listLoaded && !listError ? indexActiveRecommendationsByConcept(analysisItems) : new Map()),
    [listLoaded, listError, analysisItems],
  );

  const handleOpenLinkedRecommendation = useCallback((id: string) => {
    setActiveTab("analysis");
    if (onOpenRecommendationRef.current) {
      onOpenRecommendationRef.current(id);
    } else {
      setLocalExpandedId(id);
    }
  }, []);

  const observationItems = useMemo(
    () => activeRecommendations.filter((item) => recommendationOrigin(item.dedupeKey) === "observations"),
    [activeRecommendations],
  );

  const visibleItems = { analysis: analysisItems, observations: observationItems, history: historyRecommendations }[activeTab];

  const tabLoaded = activeTab === "history" ? (historyLoaded || legacyInbox) : listLoaded;

  const historyBadgeCount = computeHistoryBadgeCount({
    legacyInbox,
    historyLoaded,
    historyTotal,
    loadedCount: historyRecommendations.length,
  });

  function renderCard(recommendation: WorkflowRecommendation) {
    return (
      <RecommendationCard
        key={recommendation.id}
        recommendation={recommendation}
        showOriginBadge={activeTab === "history"}
        onDismiss={(id) => void handleDismiss(id)}
        onSelectSession={onSelectSession}
        knownSessionIds={knownSessionIds}
        onFixWithAi={onFixWithAi}
        onDraftInNewSession={onDraftInNewSession}
        canFixWithAi={canFixWithAi}
        dismissing={dismissing === recommendation.id}
        error={dismissErrors[recommendation.id] || undefined}
        refreshing={listRefreshing}
        evidenceRevision={evidenceRevision}
        focused={recommendation.id === focusedRecommendationId}
        expanded={recommendation.id === expandedRecommendationId}
        onToggle={() => toggleRecommendation(recommendation.id)}
        focusRequested={recommendation.id === focusRecommendationId}
        onFocusHandled={() => {
          if (recommendation.id === focusRecommendationId) {
            onRecommendationFocusHandled?.(recommendation.id);
          }
        }}
      />
    );
  }

  let gate: ReactNode = null;
  if (!hasWorkspace) {
    gate = <EmptyState message="Choose a workspace to view recommendations." />;
  } else if (!taskmasterReady) {
    gate = <p role="status">Taskmaster is unavailable while the workspace or backend is not ready.</p>;
  }

  return (
    <section className="recommendations-panel">
      <div className="recommendations-panel-header">
        <div>
          <h2>Recommendations</h2>
        </div>
        <div className="recommendations-panel-actions">
          <button
            type="button"
            className="recommendation-primary"
            disabled={!hasWorkspace || !taskmasterReady || isUnavailable || isPrivacyBlocked || isRunning}
            onClick={() => void handleAnalyze()}
          >
            {isRunning ? "Analyzing…" : "Analyze repo"}
          </button>
          {isRunning && (
            <button
              type="button"
              className="recommendation-cancel"
              disabled={cancellingRun || startingRun || brainStatus?.run?.state !== "running"}
              onClick={() => void handleCancel()}
            >
              {cancellingRun ? "Cancelling…" : "Cancel"}
            </button>
          )}
          {onOpenSettings && (
            <button
              type="button"
              className="recommendation-settings-button"
              aria-label="Recommendations settings"
              title="Recommendations settings"
              onClick={onOpenSettings}
            >
              <Settings size={16} aria-hidden="true" />
            </button>
          )}
        </div>
      </div>

      {gate ?? (
        <>
          {isUnavailable && (
            <div className="brain-unavailable-notice" role="status">
              <p>
                {brainStatus?.unavailableReason || "Configure Codex or Claude Code to run Brain analysis."}
              </p>
              {onOpenSettings && (
                <button type="button" onClick={onOpenSettings}>
                  Open Recommendations settings
                </button>
              )}
            </div>
          )}

          {!isUnavailable && privacyNotice && (
            <div className="brain-unavailable-notice" role="status">
              <p>
                <strong>{privacyNotice.title}:</strong> {privacyNotice.message}
              </p>
              {(onOpenPrivacySettings ?? onOpenSettings) && (
                <button type="button" onClick={onOpenPrivacySettings ?? onOpenSettings}>
                  {privacyNotice.actionLabel}
                </button>
              )}
            </div>
          )}

          <BrainReadinessCard
            key={source.scope}
            status={brainStatus}
            loading={brainLoading}
            loadError={brainLoadError}
            actionError={brainActionError}
            isRunning={isRunning}
            startingRun={startingRun}
            startingFocusConceptId={startingFocusConceptId}
            canAnalyze={hasWorkspace && taskmasterReady && !isUnavailable && !isPrivacyBlocked}
            nowMs={nowMs}
            selectedSnapshotId={selectedSnapshotId}
            onSelectSnapshot={setSelectedSnapshotId}
            linkedRecommendationsByConcept={linkedRecommendationsByConcept}
            onOpenRecommendation={handleOpenLinkedRecommendation}
            onCreateRecommendationFromNextStep={(snapshotId, conceptId) =>
              void handleCreateRecommendationFromNextStep(snapshotId, conceptId)}
            onRetry={() => void refreshBrainStatus(false)}
          />

          <div className="recommendations-tabs" role="tablist" aria-label="Recommendation categories">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "analysis"}
              className={`recommendations-tab${activeTab === "analysis" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("analysis")}
            >
              {`Analysis (${analysisItems.length})`}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "observations"}
              className={`recommendations-tab${activeTab === "observations" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("observations")}
            >
              {`Observations (${observationItems.length})`}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "history"}
              className={`recommendations-tab${activeTab === "history" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("history")}
            >
              {`History (${historyBadgeCount})`}
            </button>
          </div>

          {listError && (
            <div className="recommendations-list-error" role="alert">
              <p className="recommendation-error">{listError}</p>
              <button
                type="button"
                onClick={() => void refreshRecommendations({ includeHistory: activeTab === "history" })}
              >
                Retry
              </button>
            </div>
          )}

          <DiagnosticList diagnostics={listLoaded ? diagnostics : []} />

          {activeTab === "history" && historyWindow?.hasOlder && (
            <p className="recommendation-history-window">
              Showing {historyRecommendations.length} of {historyTotal} saved records.
            </p>
          )}

          {!tabLoaded && listRefreshing && !listError && (
            <p role="status">Loading recommendations…</p>
          )}

          {tabLoaded && !listError && visibleItems.length === 0 && (
            <EmptyState message={emptyTabMessage(activeTab, legacyInbox)} />
          )}

          {visibleItems.length > 0 && (
            <div className="recommendations-card-list" role="tabpanel">
              {visibleItems.map(renderCard)}
            </div>
          )}
        </>
      )}
    </section>
  );
}

export default RecommendationsPanel;
