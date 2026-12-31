import { useSessionTrial } from "./useSessionTrial";
import { isUnverifiedAdvice } from './advice.ts';
import { isSessionAlive } from "./sessionRuntimeState";
import orkworksIcon from "../build/icon-dark.svg?no-inline";
import { useCallback, useEffect, useMemo, useReducer, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";
import ApplicationShell, { type InspectorDestination, type ShellCommand } from "./components/ApplicationShell";
import ShellPreferencesNotice from "./components/ShellPreferencesNotice";
import WorkspaceHookNotice from "./components/WorkspaceHookNotice";
import { useSessionsWithPredecessor } from "./useSessionsWithPredecessor";
import { useShellPreferences } from "./useShellPreferences";
import NewSessionDialog from "./components/NewSessionDialog";
import FixWithAiDialog from "./components/FixWithAiDialog";
import PeonHealthNotice from "./components/PeonHealthNotice";
import { createTaskmasterHistory } from "./privacyAuthority";
import ProviderPermissionNotice from "./components/ProviderPermissionNotice";
import SettingsModal from "./components/SettingsModal";
import GettingStarted from "./components/GettingStarted";
import ModalBackdrop from "./components/ModalBackdrop";
import type { SettingsSection } from "./components/SettingsModal";
import ToastRack from "./components/ToastRack";
import { WorkspaceHistoryDropdown } from "./components/WorkspaceHistoryDropdown";
import { rememberWorkspaceOpened } from "./gettingStarted";
import { WorkspaceHistoryList } from "./components/WorkspaceHistoryList";
import {
  EMPTY_UNREAD_STATE,
  acknowledgeSession,
  clearUnread,
  trackUnread,
  type UnreadState,
} from "./sessionUnread";
import { VOCAB } from "./labels";
import { pushToast } from "./feedback";
import { activeNewSessionHarnesses } from "./newSessionDialogState";
import WorktreeTransfer from "./components/WorktreeTransfer";
import { buildOrdinaryContinuationDraft, ordinaryContinuationBlockReason, worktreeTransferSource, type OrdinaryContinuationDraft } from "./ordinaryContinuation";
import { createCreationDraftRecovery, type CreationDraftRecoveryControls } from "./creationDraftRecovery";
import {
  type SessionAction,
  type ResumeStrategy,
  type SessionInfo,
  type SessionAttention,
  type WorkspaceInfo,
  type ProviderRuntimeResponse,
  type HarnessConfigEntry,
  type HarnessListResponse,
  type WorkflowRecommendation,
  listHarnesses,
  applyDebugAttention,
  getProviders,
  acceptTaskmasterRecommendation,
  acceptCleanupRecommendation,
} from "./api";
import { buildRecommendationAcceptOptions, buildFixPromptDraft, readImprovementReference } from "./taskmaster";
import {
  buildRecommendationComposerSeed,
  canDraftRecommendationInNewSession,
  eligibleFixTargetSessions,
  handleAcceptedFixWithAi,
  isLiveCodingToolSession,
  resolveDefaultFixTargetSessionId,
  type RecommendationComposerSeed,
} from "./taskmasterFixHandoff";
import { harnessDisplayName, sessionCodingTool } from "./sessionProviderContext";
import { applyMainProcessAppearance, normalizeAppearanceSettings, resolveAppearance } from "./theme";
import { disposeTerminal, getTerminal, pruneTerminals, getLiveTerminalCount, getLiveTerminalIds } from "./terminalStore";
import { captureRendererHealth, captureRendererMetrics, type RendererHealthSample } from "./rendererHealthProbe";
import type { AppSettings } from "./appSettingsTypes";
import type { CreateSessionOptions } from "./harnessTypes";
import type { ActiveHarnessSaveResult, BackendLifecycleEvent, InitialWorkspaceSnapshot, IntegrationKey, UpdateStatus, WorkspaceHistoryDiagnostic } from "./orkworksWindow";
import { shouldEnableSessionPolling, type BackendStatus } from "./backendPollingGate";
import { nextPendingWorkspacePath, shouldShowWorkspacePickerConnecting } from "./workspacePickerState";
import { WorkspacePickerConnecting } from "./components/WorkspacePickerConnecting";
import { probeBackendHealth } from "./backendHealthProbe";
import { createBackendRetryGuard } from "./backendRetryGuard";
import { createWorkspaceSessionController } from "./workspaceSessionController";
import { createShellNavigationController, resolveVisiblePreview, resolveVisibleReviewDocument } from "./shellNavigation";

import ReviewPanel from "./components/ReviewPanel";

type UpdateChannel = "latest" | "nightly" | null;

function resolveUpdateChannel(
  status: UpdateStatus,
  current: UpdateChannel,
): UpdateChannel {
  if ("channel" in status) return status.channel;
  if ("candidate" in status && status.candidate) return status.candidate.identity.channel;
  return current;
}

function isRebuildableNavigationDiagnostic(diagnostic: string | null): boolean {
  return diagnostic === "corrupt_record" || diagnostic === "unsupported_version";
}

function isBackendRecoveryVisible(backendStatus: BackendStatus): boolean {
  return backendStatus === "unreachable" || backendStatus === "exhausted" || backendStatus === "unresolved";
}

function backendRecoveryCopy(
  backendStatus: BackendStatus,
  workspaceSwitchDiagnostic: string | null,
): { heading: string; message: string } {
  const heading = backendStatus === "unresolved" ? "Workspace cleanup unresolved" : "Backend unavailable";
  if (workspaceSwitchDiagnostic !== null) {
    return { heading, message: workspaceSwitchDiagnostic };
  }
  const message = backendStatus === "exhausted"
    ? "OrkWorks could not start its sidecar after several attempts."
    : "OrkWorks lost its connection to the sidecar.";
  return { heading, message };
}

function fixWithAiDialogPresentation(recommendation: WorkflowRecommendation): {
  initialPrompt: string;
  promptReadOnly: boolean;
  title: string;
  confirmLabel: string;
} {
  const refVersion = readImprovementReference(recommendation.assessment)?.version ?? 0;
  const isV2OrV3 = refVersion === 2 || refVersion === 3;
  const isInvestigation = recommendation.assessment?.improvementReference?.intent === "investigation";
  const isV1Investigation = recommendation.assessment?.improvementReference?.version === 1 && isInvestigation;
  const initialPrompt = isV2OrV3 || isV1Investigation
    ? buildFixPromptDraft(recommendation)
    : recommendation.completionPacket?.action.prompt ?? buildFixPromptDraft(recommendation);
  return {
    initialPrompt,
    promptReadOnly: isV2OrV3 || Boolean(recommendation.completionPacket) || isInvestigation,
    title: isInvestigation ? "Investigate with AI" : "Fix with AI",
    confirmLabel: isInvestigation ? "Start investigation" : "Send to session",
  };
}

function buildReviewDocumentIdentity(
  visibleReviewDocument: ReturnType<typeof resolveVisibleReviewDocument>,
) {
  if (!visibleReviewDocument) return null;
  return {
    kind: visibleReviewDocument.kind,
    selectionId: visibleReviewDocument.selectionId,
    artifactId: visibleReviewDocument.artifactId,
  };
}

function buildComposerRecoveryProps(
  hasSeed: boolean,
  draftRecovery: ReturnType<typeof createCreationDraftRecovery>,
  creationScope: { workspaceIdentity: string; generation: number },
): CreationDraftRecoveryControls | undefined {
  if (hasSeed) return undefined;
  return {
    ...draftRecovery.view(creationScope),
    begin: (snapshot, withoutRecovery, acknowledgment) =>
      draftRecovery.begin(creationScope, snapshot, withoutRecovery, acknowledgment),
    restore: id => draftRecovery.restore(creationScope, id),
    discard: id => draftRecovery.discard(creationScope, id),
  };
}

function settingsWorkspaceGeneration(
  backendStatus: BackendStatus,
  isSwitchingWorkspace: boolean,
  sessionAdmissionEnabled: boolean,
  workspaceGeneration: number,
): number | null {
  return backendStatus === "connected" && !isSwitchingWorkspace && sessionAdmissionEnabled
    ? workspaceGeneration
    : null;
}

function App() {
  const [backendStatus, setBackendStatus] = useState<BackendStatus>("picker");
  const { preferences: shellPreferences, change: changeShellPreferences, reset: resetShellPreferences, needsRebuild: shellNeedsRebuild, migrationNotice: shellMigrationNotice, dismissMigrationNotice } = useShellPreferences();
  const [sessionAdmissionEnabled, setSessionAdmissionEnabled] = useState(false);
  const [sessionsSourceStatus, setSessionsSourceStatus] = useState<"loading" | "ready" | "unavailable">("loading");
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const shellNavigationControllerRef = useRef<ReturnType<typeof createShellNavigationController> | null>(null);
  shellNavigationControllerRef.current ??= createShellNavigationController({
    onPlanObserved: (sessionId) => {
      setSessions(previous => previous.map(session => session.id === sessionId
        ? { ...session, hasOpenablePlan: true } : session));
    },
  });
  const shellNavigationController = shellNavigationControllerRef.current;
  const navigationSnapshot = useSyncExternalStore(
    shellNavigationController.subscribe,
    shellNavigationController.getSnapshot,
  );
  const shellNavigation = navigationSnapshot.navigation;
  const review = navigationSnapshot.review;
  const preview = navigationSnapshot.preview;
  const navigationDiagnostic = navigationSnapshot.navigationDiagnostic;
  const navigationRebuilding = navigationSnapshot.navigationRebuilding;
  const requestShellCommand = useCallback((command: ShellCommand, reveal = false) => {
    shellNavigationController.dispatchCommand(command, reveal);
  }, [shellNavigationController]);
  const activeSessionId = shellNavigation.activeSessionId;
  const [unreadState, setUnreadState] = useState<UnreadState>(EMPTY_UNREAD_STATE);
  const [workspace, setWorkspace] = useState<WorkspaceInfo | null>(null);
  const [workspaceHistoryDiagnostic, setWorkspaceHistoryDiagnostic] = useState<WorkspaceHistoryDiagnostic | null>(null);
  const [workspaceSwitchDiagnostic, setWorkspaceSwitchDiagnostic] = useState<string | null>(null);
  const [pendingWorkspacePath, setPendingWorkspacePath] = useState<string | null>(null);
  const [isSwitchingWorkspace, setIsSwitchingWorkspace] = useState(false);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [gettingStartedOpen, setGettingStartedOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const saveDesktopSessionNotifications = useCallback(async (enabled: boolean) => {
    await window.orkworks.saveDesktopSessionNotifications(enabled);
    setSettings(current => current && { ...current, desktopSessionNotifications: enabled });
  }, []);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("tools");
  const [settingsUsageOpener, setSettingsUsageOpener] = useState<HTMLButtonElement>();
  const [updateState, setUpdateState] = useState<{
    status: UpdateStatus | null;
    currentVersion: string | null;
    channel: UpdateChannel;
  }>({ status: null, currentVersion: null, channel: null });
  const [settingsRuntime, setSettingsRuntime] = useState<ProviderRuntimeResponse | null>(null);
  const [providerRuntime, setProviderRuntime] = useState<ProviderRuntimeResponse | null>(null);
  const [noProvidersPrompt, setNoProvidersPrompt] = useState(false);
  const [resumingSessionIds, setResumingSessionIds] = useState<ReadonlySet<string>>(new Set());
  const [resumeTick, setResumeTick] = useState(0);
  const [harnesses, setHarnesses] = useState<HarnessConfigEntry[]>([]);
  const [harnessListStatus, setHarnessListStatus] = useState<"loading" | "ready" | "failed">("loading");
  const harnessListRequest = useRef(0);
  const [harnessDocumentRevision, setHarnessDocumentRevision] = useState<string | null>(null);
  const [activeHarnessIds, setActiveHarnessIds] = useState<string[]>([]);
  const [newSessionOpen, setNewSessionOpen] = useState(false);
  const [continuationSeed, setContinuationSeed] = useState<OrdinaryContinuationDraft | null>(null);
  const [recommendationSeed, setRecommendationSeed] = useState<RecommendationComposerSeed | null>(null);
  const [automaticComposerDismissed, setAutomaticComposerDismissed] = useState(false);
  const composerIntent = useRef(0);
  const [, bumpRecoveryRevision] = useReducer((revision: number) => revision + 1, 0);
  const draftRecoveryRef = useRef<ReturnType<typeof createCreationDraftRecovery> | null>(null);
  draftRecoveryRef.current ??= createCreationDraftRecovery(bumpRecoveryRevision);
  const draftRecovery = draftRecoveryRef.current;
  const permissionGeneration = settingsWorkspaceGeneration(
    backendStatus, isSwitchingWorkspace, sessionAdmissionEnabled, shellNavigation.workspaceGeneration,
  );
  const trial = useSessionTrial(workspace?.workspaceIdentity, permissionGeneration);
  const permissionWorkspace = workspace?.workspaceIdentity ?? workspace?.path;
  const taskmasterHistory = useMemo(() => permissionGeneration !== null && permissionWorkspace
    ? createTaskmasterHistory(permissionWorkspace)
    : undefined, [permissionGeneration, permissionWorkspace]);
  const creationScope = useMemo(() => ({
    workspaceIdentity: workspace?.workspaceIdentity ?? "",
    generation: shellNavigation.workspaceGeneration,
  }), [workspace?.workspaceIdentity, shellNavigation.workspaceGeneration]);
  const closeNewSession = useCallback(() => {
    composerIntent.current += 1;
    setNewSessionOpen(false);
    setContinuationSeed(null);
    setRecommendationSeed(null);
    setAutomaticComposerDismissed(true);
  }, []);
  const cancelNewSession = useCallback(() => {
    draftRecovery.abandon(creationScope);
    closeNewSession();
  }, [draftRecovery, creationScope, closeNewSession]);
  const backendRetryGuardRef = useRef(createBackendRetryGuard());
  const workspaceLifecycleRef = useRef({ generation: 0, readyGeneration: null as number | null });
  const initialWorkspaceSnapshotRef = useRef<{
    generation: number;
    promise: Promise<InitialWorkspaceSnapshot>;
  } | null>(null);
  const workspaceSessionControllerRef = useRef<ReturnType<typeof createWorkspaceSessionController> | null>(null);
  workspaceSessionControllerRef.current ??= createWorkspaceSessionController({
    initialAdmissionEnabled: false,
    onWorkspace: (info) => {
      shellNavigationController.fenceRuntime({ workspace: info });
      setWorkspace(info);
      setActiveHarnessIds(info?.activeHarnessIds ?? []);
    },
    onSessionSourceStatus: setSessionsSourceStatus,
    onResumingSessions: setResumingSessionIds,
    onSessions: (next) => {
      const list = [...next];
      shellNavigationController.fenceRuntime({ sessions: list });
      setSessions(list);
    },
    onActiveSession: (sessionId, cause) => {
      shellNavigationController.handleOwnerActiveSession(sessionId, cause);
    },
    onError: ({ message }) => pushToast("error", message),
    deps: {
      // Controller pruning retains only non-historical runtime attachments.
      pruneTerminals: (ids) => pruneTerminals(ids),
      disposeTerminal,
    },
  });
  const workspaceSessionController = workspaceSessionControllerRef.current;

  const handleBackendLifecycle = useCallback((event: BackendLifecycleEvent) => {
    workspaceSessionController.setAdmissionEnabled(event.state === "ready");
    setSessionAdmissionEnabled(event.state === "ready");
    const generation = workspaceLifecycleRef.current.generation + 1;
    workspaceLifecycleRef.current = {
      generation,
      readyGeneration: event.state === "ready" ? generation : workspaceLifecycleRef.current.readyGeneration,
    };
    draftRecovery.transition(event.state === "ready" && event.workspace ? {
      workspaceIdentity: event.workspace.workspaceIdentity ?? "", generation,
    } : null);
    closeNewSession();
    setFixRequest(null);
    setAutomaticComposerDismissed(false);
    setProviderRuntime(null);
    shellNavigationController.handleLifecycleTransition(
      generation,
      event.state,
      event.state === "ready" ? event.workspace : undefined,
    );
    setPendingWorkspacePath((current) => nextPendingWorkspacePath(current, event.state));
    if (event.state === "ready") {
      setIsSwitchingWorkspace(false);
      setWorkspaceSwitchDiagnostic(null);
      workspaceSessionController.setPollingEnabled(false);
      void workspaceSessionController.adoptRestoredWorkspace(event.workspace);
      if (event.workspace) rememberWorkspaceOpened();
      setWorkspaceHistoryDiagnostic(event.historyDiagnostic);
      setBackendStatus("connected");
    } else if (event.state === "picker") {
      setIsSwitchingWorkspace(false);
      setWorkspaceSwitchDiagnostic(event.failure?.message ?? null);
      workspaceSessionController.setPollingEnabled(false);
      void workspaceSessionController.adoptRestoredWorkspace(null);
      setBackendStatus("picker");
    } else if (event.state === "opening" || event.state === "closing") {
      setIsSwitchingWorkspace(true);
      if (event.state === "opening") setWorkspaceSwitchDiagnostic(null);
      setBackendStatus("connecting…");
    } else if (event.state === "unresolved") {
      setIsSwitchingWorkspace(false);
      setWorkspaceSwitchDiagnostic(event.failure.message);
      setBackendStatus("unresolved");
    } else if (event.state === "failed") {
      setBackendStatus("unreachable");
    } else if (event.state === "exhausted") {
      setBackendStatus("exhausted");
    } else {
      setBackendStatus("connecting…");
    }
  }, [workspaceSessionController, shellNavigationController, draftRecovery, closeNewSession]);

  useEffect(() => window.orkworks.onBackendLifecycle(handleBackendLifecycle), [handleBackendLifecycle]);

  useEffect(() => window.orkworks.onUpdateStatus((status) => {
    setUpdateState((current) => ({
      status,
      currentVersion: "currentVersion" in status ? status.currentVersion : current.currentVersion,
      channel: resolveUpdateChannel(status, current.channel),
    }));
  }), []);

  const handleRetryBackend = useCallback(() => {
    setBackendStatus("connecting…");
    const token = backendRetryGuardRef.current.begin();
    void window.orkworks.retryBackend()
      .then((result) => {
        // A superseded retry (e.g. a rapid double-click) must not clobber a
        // newer retry that is still in flight or already succeeded — see #356.
        if (!backendRetryGuardRef.current.isCurrent(token)) return;
        if (!result.ok) {
          setPendingWorkspacePath(null);
          setWorkspaceSwitchDiagnostic(result.failure.message);
          setBackendStatus(result.state);
        }
      })
      .catch(() => {
        // A genuine IPC failure has no lifecycle result to preserve, so it is
        // the only retry failure that maps to unreachable.
        if (backendRetryGuardRef.current.isCurrent(token)) {
          setBackendStatus("unreachable");
          setPendingWorkspacePath(null);
        }
      });
  }, []);

  const handleBackendUnavailable = useCallback(() => {
    shellNavigationController.fenceRuntime({ backendConnected: false });
    setPendingWorkspacePath(null);
    setBackendStatus("unreachable");
  }, [shellNavigationController]);

  useEffect(() => {
    const intervalMs = settings?.debug?.rendererHealthLogMs ?? 0;
    if (!intervalMs || intervalMs < 1) {
      (window as unknown as { __orkworksCaptureRendererHealth?: unknown }).__orkworksCaptureRendererHealth = undefined;
      return;
    }
    const deps = {
      panelCountProvider: () => document.querySelectorAll("[data-shell-region]").length,
      liveTerminalCountProvider: () => getLiveTerminalCount(),
      liveTerminalIdsProvider: () => getLiveTerminalIds(),
    };
    const timer = window.setInterval(() => {
      const sample = captureRendererMetrics(deps);
      console.info("[orkworks:health]", sample);
    }, intervalMs);
    (window as unknown as { __orkworksCaptureRendererHealth?: () => RendererHealthSample }).__orkworksCaptureRendererHealth =
      () => captureRendererHealth(deps);
    return () => {
      window.clearInterval(timer);
      (window as unknown as { __orkworksCaptureRendererHealth?: unknown }).__orkworksCaptureRendererHealth = undefined;
    };
  }, [settings?.debug?.rendererHealthLogMs]);

  useEffect(() => () => {
    workspaceSessionController.dispose();
    shellNavigationController.dispose();
    draftRecovery.dispose();
  }, [workspaceSessionController, shellNavigationController, draftRecovery]);

  useEffect(() => {
    const enabled = shouldEnableSessionPolling(backendStatus, workspace !== null, isSwitchingWorkspace);
    workspaceSessionController.setPollingEnabled(enabled);
    return () => workspaceSessionController.setPollingEnabled(false);
  }, [backendStatus, workspace, isSwitchingWorkspace, workspaceSessionController]);

  useEffect(() => {
    if (backendStatus !== "connecting…") return;
    let cancelled = false;

    void probeBackendHealth({
      getBackendUrl: () => window.orkworks.getBackendUrl(),
      fetch: (url) => fetch(url),
      delay: (ms) => new Promise((r) => setTimeout(r, ms)),
    }).then((result) => {
      if (!cancelled) {
        setPendingWorkspacePath(null);
        setBackendStatus(result);
      }
    });

    return () => {
      cancelled = true;
    };
  }, [backendStatus]);

  const refreshSessions = useCallback(() => workspaceSessionController.refreshSessions(), [workspaceSessionController]);

  const refreshHarnesses = useCallback(async (): Promise<HarnessListResponse> => {
    const request = ++harnessListRequest.current;
    setHarnessListStatus("loading");
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      const list = await listHarnesses(baseUrl);
      if (request === harnessListRequest.current) {
        setHarnesses(list.harnesses);
        setHarnessDocumentRevision(list.documentRevision);
        setHarnessListStatus("ready");
      }
      return list;
    } catch (error) {
      if (request === harnessListRequest.current) setHarnessListStatus("failed");
      throw error;
    }
  }, []);

  useEffect(() => {
    if (backendStatus !== "connected") {
      setHarnessListStatus("loading");
      return;
    }
    void refreshHarnesses().catch(() => {
      // New session reports the failed lookup and keeps Shell available.
    });
    return () => { harnessListRequest.current += 1; };
  }, [backendStatus, refreshHarnesses]);

  const filteredHarnesses = activeNewSessionHarnesses(harnesses, activeHarnessIds);
  const activeSession = sessions.find((session) => session.id === activeSessionId);
  const shownSessions = useSessionsWithPredecessor(
    sessions, activeSessionId, workspace?.sessionReadProtocol === 2, shellNavigation.workspaceGeneration,
  );
  const fixTargetSessions = useMemo(() => eligibleFixTargetSessions(sessions), [sessions]);
  const fixTargetOptions = useMemo(
    () => fixTargetSessions.map((session) => ({
      id: session.id,
      label: session.label,
      toolLabel: harnessDisplayName(harnesses, sessionCodingTool(session)) || undefined,
    })),
    [fixTargetSessions, harnesses],
  );
  const reviewEnrichmentPending = activeSession?.enrichment?.state === "pending";
  const visibleReviewDocument = resolveVisibleReviewDocument(
    review.document,
    activeSession,
    shellNavigation.workspaceGeneration,
    backendStatus === "connected",
  );
  const visiblePreview = resolveVisiblePreview(
    preview, activeSession, shellNavigation.workspaceGeneration, backendStatus === "connected",
  );

  useEffect(() => {
    shellNavigationController.syncRuntime({
      backendConnected: backendStatus === "connected",
      admissionEnabled: sessionAdmissionEnabled,
      workspace,
      sessions,
    });
  }, [backendStatus, sessionAdmissionEnabled, workspace, sessions, activeSessionId, shellNavigation.workspaceGeneration, shellNavigationController]);

  const rebuildNavigation = useCallback(() => shellNavigationController.rebuildNavigation(), [shellNavigationController]);
  const requestIndependentReview = useCallback(
    (sessionId: string, kind?: import("./api").PlanDocumentKind, selectionId?: string) =>
      shellNavigationController.requestIndependentReview(sessionId, kind, selectionId),
    [shellNavigationController],
  );
  const openReview = useCallback(
    (kind?: import("./api").PlanDocumentKind) => { void shellNavigationController.openReview(kind); },
    [shellNavigationController],
  );
  const selectTerminalPlan = useCallback(
    (sessionId: string, path: string) => shellNavigationController.selectTerminalPlan(sessionId, path),
    [shellNavigationController],
  );
  const openDocumentPreview = useCallback(
    (kind: import("./api").PlanDocumentKind) => shellNavigationController.openDocumentPreview(kind),
    [shellNavigationController],
  );
  const refreshDocumentPreview = useCallback(
    () => { void shellNavigationController.refreshDocumentPreview(); },
    [shellNavigationController],
  );
  const openPreviewInReview = useCallback(
    () => shellNavigationController.openPreviewInReview(),
    [shellNavigationController],
  );
  const refreshReview = useCallback(
    () => { void shellNavigationController.refreshReview(); },
    [shellNavigationController],
  );
  const closeReview = useCallback(
    () => shellNavigationController.closeReview(),
    [shellNavigationController],
  );

  useEffect(() => {
    if (shellNavigation.visibleFallbackReason) {
      pushToast("info", shellNavigation.visibleFallbackReason);
    }
  }, [shellNavigation.visibleFallbackReason]);

  const handleSaveActiveHarnesses = useCallback(async (ids: string[], scope?: IntegrationKey): Promise<ActiveHarnessSaveResult> => {
    const result = scope
      ? await window.orkworks.enableHarnessIntegrationImmediate(ids, scope.adapterId, scope.targetId)
      : await window.orkworks.saveActiveHarnessesWithIntegrations(ids);
    if (result.activeHarnesses.outcome === "persisted") {
      setActiveHarnessIds(ids);
    }
    return result;
  }, []);

  const handleOpenWorkspace = useCallback(async () => {
    // window.orkworks.openWorkspace() shows a native picker, then (if
    // confirmed) kills the old sidecar and boots a new one on a new port
    // before its own POST /workspace resolves. `workspace` state stays
    // pointed at the OLD workspace for that entire window, so anything
    // gated only on "is a workspace set" (e.g. RecommendationsPanel's
    // polling) would keep hitting the backend and could race a poll tick
    // against the new sidecar's not-yet-set workspace, reproducing the
    // startup 409 via a switch instead. isSwitchingWorkspace covers that
    // whole window regardless of outcome (confirmed, cancelled, or failed).
    setPendingWorkspacePath(null);
    setIsSwitchingWorkspace(true);
    try {
      // Adoption is owned by the backend-lifecycle "ready" handler: main
      // publishes the restored workspace with that event, and open-workspace
      // resolves with the same restoration. Adopting here as well would run
      // the adoption twice — a second /sessions fetch that clears and
      // repopulates the just-adopted list (the issue #357 flash).
      await window.orkworks.openWorkspace();
    } catch {
      pushToast("error", "Couldn't open workspace.");
    } finally {
      setIsSwitchingWorkspace(false);
    }
  }, []);

  const handleOpenRememberedWorkspace = useCallback(async (path: string) => {
    setPendingWorkspacePath(path);
    setIsSwitchingWorkspace(true);
    try {
      const opened = await window.orkworks.openRememberedWorkspace(path);
      if (!opened) setPendingWorkspacePath(null);
    } catch {
      setPendingWorkspacePath(null);
      pushToast("error", "Couldn't open workspace.");
    } finally {
      setIsSwitchingWorkspace(false);
    }
  }, []);

  const handleWorkspaceHistoryError = useCallback((message: string) => {
    pushToast("error", message);
  }, []);

  useEffect(() => {
    window.orkworks.getSettings().then((loaded) => {
      setSettings(loaded);
      const osPrefersDark = window.matchMedia?.("(prefers-color-scheme: dark)")?.matches ?? true;
      const initial = window.orkworks.getInitialAppearance?.()
        ?? resolveAppearance(normalizeAppearanceSettings(loaded.appearance), osPrefersDark);
      applyMainProcessAppearance(initial);
    }).catch(() => {
      pushToast("error", "Couldn't load app settings.");
    });
  }, []);

  useEffect(() => {
    return window.orkworks.onAppearanceChange?.(applyMainProcessAppearance);
  }, []);

  const openSettings = useCallback(async (section: SettingsSection = "tools", usageOpener?: HTMLButtonElement) => {
    setSettingsSection(section);
    try {
      const loaded = await window.orkworks.getSettings();
      setSettings(loaded);
      setSettingsUsageOpener(usageOpener);
      setSettingsOpen(true);
    } catch {
      pushToast("error", "Couldn't open settings.");
    }
  }, []);

  // Settings and the composer have separate request lifetimes. A late Settings
  // reply must never replace a newer observation in the continuation dialog.
  useEffect(() => {
    if (!settingsOpen) return;
    let cancelled = false;
    setSettingsRuntime(null);
    void window.orkworks.getBackendUrl().then(getProviders).then(runtime => {
      if (!cancelled) setSettingsRuntime(runtime);
    }).catch(() => {});
    return () => { cancelled = true; };
  }, [settingsOpen, shellNavigation.workspaceGeneration]);

  const checkForUpdates = useCallback(async () => {
    try {
      await window.orkworks.checkForUpdates();
    } catch {
      pushToast("error", "Couldn't check for updates.");
    }
  }, []);

  const downloadUpdate = useCallback(async () => {
    try {
      await window.orkworks.downloadUpdate();
    } catch {
      pushToast("error", "Couldn't download the update.");
    }
  }, []);

  const handleCreateSession = useCallback(async () => {
    if (!workspaceSessionController.isAdmissionEnabled()) return;
    composerIntent.current += 1;
    setContinuationSeed(null);
    setRecommendationSeed(null);
    setNewSessionOpen(true);
    requestShellCommand("new-session");
  }, [workspaceSessionController, requestShellCommand]);

  const handleContinueInFreshSession = useCallback((session: SessionInfo & {
    handoverCheckpoint?: { observedAt?: string } | null;
  }) => {
    const transferSource = worktreeTransferSource(session);
    if (!workspaceSessionController.isAdmissionEnabled() || (!transferSource && ordinaryContinuationBlockReason(session))) return;
    composerIntent.current += 1;
    setRecommendationSeed(null);
    setProviderRuntime(null);
    setContinuationSeed({
      ...buildOrdinaryContinuationDraft(
        transferSource ? { ...session, cwd: transferSource.root, branch: transferSource.branch } : session,
        transferSource ? undefined : { workspacePath: workspace?.path },
      ),
      transferSource,
      checkpointAt: session.handoverCheckpoint?.observedAt,
    });
    setNewSessionOpen(true);
    requestShellCommand("new-session");
  }, [workspaceSessionController, requestShellCommand, workspace?.path]);

  const handleDraftRecommendationInNewSession = useCallback((recommendation: WorkflowRecommendation) => {
    if (!workspaceSessionController.isAdmissionEnabled()) return;
    if (!canDraftRecommendationInNewSession(recommendation)) {
      pushToast("error", "This recommendation cannot be drafted in a new session.");
      return;
    }
    try {
      const seedKey = `${recommendation.id}:${++composerIntent.current}`;
      const seed = buildRecommendationComposerSeed(recommendation, filteredHarnesses, seedKey);
      setContinuationSeed(null);
      setRecommendationSeed(seed);
      setNewSessionOpen(true);
      requestShellCommand("new-session");
    } catch {
      pushToast("error", "This recommendation uses an unsupported handoff.");
    }
  }, [workspaceSessionController, filteredHarnesses, requestShellCommand]);

  const showNewSession = sessionAdmissionEnabled && !isSwitchingWorkspace && !!workspace &&
    (newSessionOpen || (sessionsSourceStatus !== "loading" && activeSessionId === null && !automaticComposerDismissed));

  useEffect(() => {
    if (!showNewSession) return;
    setProviderRuntime(null);
    if (settingsOpen) return;
    let cancelled = false;
    void window.orkworks.getBackendUrl().then(getProviders).then(runtime => {
      if (!cancelled) setProviderRuntime(runtime);
    }).catch(() => {});
    return () => { cancelled = true; };
  }, [showNewSession, shellNavigation.workspaceGeneration, continuationSeed, settingsOpen]);

  const handleConfirmNewSession = useCallback(async (opts: CreateSessionOptions, attemptId?: number) => {
    if (!draftRecovery.isCurrent(creationScope) || (attemptId !== undefined && !draftRecovery.ownsAttempt(creationScope, attemptId))) return;
    const intent = composerIntent.current;
    const created = await workspaceSessionController.createSession(opts, () => intent === composerIntent.current,
      attemptId === undefined ? undefined : outcome => draftRecovery.observe(attemptId, outcome));
    if (!created || intent !== composerIntent.current) return;
    cancelNewSession();
    requestShellCommand("terminal");
    void shellNavigationController.saveNavigation("terminal");
  }, [workspaceSessionController, requestShellCommand, cancelNewSession, shellNavigationController, draftRecovery, creationScope]);

  const [fixRequest, setFixRequest] = useState<{
    recommendation: WorkflowRecommendation;
    defaultTargetSessionId: string | null;
    generation: number;
  } | null>(null);
  const fixRecommendation = fixRequest?.recommendation ?? null;

  const handleSelectSession = useCallback((id: string) => {
    const show = () => {
      cancelNewSession();
      shellNavigationController.selectSession(id);
      setUnreadState((prev) => acknowledgeSession(clearUnread(prev, id), id));
    };
    if (!workspaceSessionController.isUnlistedPastSession(id)) {
      if (workspaceSessionController.selectSession(id)) show();
      return;
    }
    void workspaceSessionController.openPastSession(id).then(isShown => { if (isShown) show(); }, (cause: unknown) => {
      pushToast("error", cause instanceof Error ? cause.message : "Couldn't open this session.");
    });
  }, [workspaceSessionController, cancelNewSession, shellNavigationController]);

  const handleFixWithAi = useCallback((recommendation: WorkflowRecommendation) => {
    if (!workspaceSessionController.isAdmissionEnabled()) return;
    const candidates = eligibleFixTargetSessions(sessions);
    if (candidates.length === 0) return;
    try { buildFixPromptDraft(recommendation); } catch {
      pushToast("error", "This recommendation uses an unsupported handoff.");
      return;
    }
    setFixRequest({
      recommendation,
      defaultTargetSessionId: resolveDefaultFixTargetSessionId(candidates, activeSessionId),
      generation: workspaceLifecycleRef.current.generation,
    });
  }, [activeSessionId, sessions, workspaceSessionController]);

  const handleRunCleanup = useCallback(async (recommendation: WorkflowRecommendation) => {
    try {
      const result = await acceptCleanupRecommendation(recommendation.id, recommendation.workspaceId);
      if (result.skipped.length === 0) {
        pushToast("info", "Cleanup complete — flagged recommendations dismissed.");
        return;
      }
      const skippedText = result.skipped
        .slice(0, 5)
        .map((entry) => `${entry.id.slice(0, 8)} is now ${entry.status}`)
        .join("; ");
      pushToast("info", `Cleanup complete. Skipped ${result.skipped.length} changed entr${result.skipped.length === 1 ? "y" : "ies"}: ${skippedText}${result.skipped.length > 5 ? "…" : ""}`);
    } catch (cause) {
      pushToast("error", "Couldn't run the cleanup.");
      throw cause;
    }
  }, []);

  const handleConfirmFixWithAi = useCallback(async (prompt: string, targetSessionId: string) => {
    setFixRequest(null);
    if (!fixRequest || !targetSessionId) {
      pushToast("error", "Couldn't send the fix — choose a live coding-tool session.");
      return;
    }
    if (fixRequest.generation !== workspaceLifecycleRef.current.generation) {
      pushToast("error", "The workspace for this fix changed. Reopen the fix to continue.");
      return;
    }
    const { recommendation } = fixRequest;
    const targetSession = sessions.find((session) => session.id === targetSessionId);
    if (!isLiveCodingToolSession(targetSession) || !workspaceSessionController.isAdmissionEnabled()) {
      pushToast("error", "Couldn't send the fix — the selected session is no longer active.");
      return;
    }
    const admissionToken = workspaceSessionController.captureAdmission();
    const lifecycleGeneration = workspaceLifecycleRef.current.generation;
    const isCurrentHandoff = () => workspaceSessionController.isAdmissionCurrent(admissionToken ?? -1)
      && workspaceLifecycleRef.current.generation === lifecycleGeneration;
    try {
      if (!await workspaceSessionController.submitActiveSession(targetSessionId, admissionToken)) return;
      if (!isCurrentHandoff()) return;
      const acceptedRecommendation = await acceptTaskmasterRecommendation(recommendation.id,
        buildRecommendationAcceptOptions(recommendation, targetSessionId, prompt), recommendation.workspaceId);
      if (!isCurrentHandoff()) return;
      handleAcceptedFixWithAi(
        acceptedRecommendation,
        sessions,
        handleSelectSession,
        (message) => pushToast("info", message),
      );
    } catch {
      pushToast("error", "Couldn't send the fix to the session.");
    }
  }, [fixRequest, sessions, workspaceSessionController, handleSelectSession]);

  // Unread ("changed since you looked") is derived by diffing attention
  // status between session snapshots; selecting a session marks it read.
  useEffect(() => {
    setUnreadState((prev) => trackUnread(prev, sessions, activeSessionId));
  }, [sessions, activeSessionId]);

  const handleSessionAction = useCallback(async (id: string, action: SessionAction, token: string) => {
    const notice = await workspaceSessionController.sessionAction(id, action, token);
    if (notice) {
      pushToast("info", `Session deleted. Managed worktree kept at ${notice.preservedWorktreePath}: ${notice.reason}`);
    }
  }, [workspaceSessionController]);

  const handleRemoveManagedWorktree = useCallback(
    (id: string, token: string) => workspaceSessionController.removeManagedWorktree(id, token),
    [workspaceSessionController],
  );

  const handleFocusTerminal = useCallback(() => {
    if (!activeSessionId) return;
    getTerminal(activeSessionId)?.terminal.focus();
  }, [activeSessionId]);

  const handleOpenRecommendation = useCallback(() => {
    requestShellCommand("recommendations", true);
  }, [requestShellCommand]);

  const handleInspect = useCallback((destination: InspectorDestination | null) => {
    shellNavigationController.inspect(destination);
  }, [shellNavigationController]);

  const handleResumeSession = useCallback(async (id: string, strategy?: ResumeStrategy) => {
    try {
      await workspaceSessionController.resumeSession(id, strategy);
      setResumeTick(t => t + 1);
    } catch {
      pushToast("error", "Couldn't resume session.");
    }
  }, [workspaceSessionController]);

  const handleRowResumeSession = useCallback((id: string) => {
    const target = sessions.find(session => session.id === id);
    if (!target || target.sessionState === "archived") return;
    if (target.resumeStrategy === "exact") void handleResumeSession(id, "exact");
    else {
      handleSelectSession(id);
      requestShellCommand("details", true);
    }
  }, [sessions, handleResumeSession, handleSelectSession, requestShellCommand]);

  const handleApplyDebugAttention = useCallback(async (id: string, attention: SessionAttention, message?: string) => {
    if (!workspaceSessionController.isAdmissionEnabled()) return;
    const admissionToken = workspaceSessionController.captureAdmission();
    try {
      await applyDebugAttention(id, attention, message);
      if (!workspaceSessionController.isAdmissionCurrent(admissionToken ?? -1)) return;
      await refreshSessions();
    } catch {
      pushToast("error", "Couldn't apply debug attention.");
    }
  }, [refreshSessions, workspaceSessionController]);

  useEffect(() => {
    let cancelled = false;
    async function loadInitialWorkspace() {
      try {
        const snapshotRequest = initialWorkspaceSnapshotRef.current ?? (() => {
          const request = {
            generation: workspaceLifecycleRef.current.generation,
            promise: window.orkworks.getInitialWorkspace(),
          };
          initialWorkspaceSnapshotRef.current = request;
          return request;
        })();
        const snapshot = await snapshotRequest.promise;
        if (cancelled) return;
        const lifecycle = workspaceLifecycleRef.current;
        if (
          lifecycle.generation !== snapshotRequest.generation
          || (lifecycle.readyGeneration !== null && lifecycle.readyGeneration >= snapshotRequest.generation)
        ) return;
        setWorkspaceHistoryDiagnostic(snapshot.historyDiagnostic);
        if (backendStatus === "connected" && !workspace && snapshot.workspace) {
          await workspaceSessionController.adoptRestoredWorkspace(snapshot.workspace);
        }
      } catch {
        // Lifecycle events remain the source of truth if the snapshot is
        // unavailable during startup.
      }
    }
    void loadInitialWorkspace();
    return () => {
      cancelled = true;
    };
  }, [backendStatus, workspace, workspaceSessionController]);

  useEffect(() => {
    if (backendStatus !== "connected" || !workspace || !settings) return;
    if (settingsOpen) return;
    if (activeHarnessIds.length === 0) {
      setNoProvidersPrompt(true);
    }
  }, [backendStatus, workspace, settings, settingsOpen, activeHarnessIds]);

  useEffect(() => {
    if (backendStatus !== "connected" || !sessionAdmissionEnabled || !activeSessionId) return;
    const sid = activeSessionId;
    workspaceSessionController.rememberActiveSession(sid).catch(() => {
      // Silent: backend may not be ready yet on first load; the next active-
      // session change will retry.
    });
  }, [activeSessionId, backendStatus, sessionAdmissionEnabled, workspaceSessionController]);

  useEffect(() => window.orkworks.onMenuCommand(({ action, panelId }) => {
    if (gettingStartedOpen) return;
    if (action === "getting-started") {
      setGettingStartedOpen(true);
      return;
    }
    if (action === "check-for-updates") {
      void openSettings("updates");
      void checkForUpdates();
      return;
    }
    if (action === "open-settings") void openSettings();
    else if (action === "new-session") void handleCreateSession();
    else if (action === "reset-layout") requestShellCommand("reset-layout");
    else if (action === "jump-to-session") requestShellCommand("jump-to-session");
    else if (action === "jump-to-next-attention-session") requestShellCommand("jump-to-next-attention-session");
    else if (action === "focus" && panelId) {
      const destination = panelId === "detail" ? "details" : panelId;
      if (["sessions", "terminal", "review", "changes", "details", "recommendations", "actions", "next-action"].includes(destination)) {
        requestShellCommand(destination as ShellCommand);
      }
    }
  }), [gettingStartedOpen, handleCreateSession, openSettings, checkForUpdates, requestShellCommand]);

  const workspaceControl = <div className="shell-workspace-control">
  {workspace ? (
    <>
      <span
        className="titlebar-text"
        title={workspace.path}
      >
        {workspace.path.split("/").pop() || workspace.path}
      </span>
      <WorkspaceHistoryDropdown
        triggerLabel="⇄"
        triggerClassName="titlebar-switch-button"
        triggerAriaLabel={VOCAB.switchWorkspace}
        currentWorkspacePath={workspace?.workspaceIdentity ?? workspace?.path ?? null}
        isSwitching={isSwitchingWorkspace}
        onOpenPath={handleOpenRememberedWorkspace}
        onOpenOtherFolder={handleOpenWorkspace}
        onError={handleWorkspaceHistoryError}
      />
    </>
  ) : (
    <span className="titlebar-text">No workspace</span>
  )}
  </div>;

  const showWorkspacePicker = !workspace && shellNavigation.inspector !== "skills";
  const showPickerConnecting = shouldShowWorkspacePickerConnecting(backendStatus, workspaceSwitchDiagnostic);
  const showBackendRecovery = isBackendRecoveryVisible(backendStatus);
  const backendRecovery = backendRecoveryCopy(backendStatus, workspaceSwitchDiagnostic);
  const focusWorkspacePicker = useCallback((picker: HTMLElement | null) => {
    picker?.focus({ preventScroll: true });
  }, []);

  return (
    <div className="app-shell" style={{ "--workspace-watermark": `url("${orkworksIcon}")` } as CSSProperties}>
      <ToastRack />
      <div className="titlebar">
        <div className="titlebar-left">
          <img className="titlebar-icon" src={orkworksIcon} alt="" draggable={false} />
          <span className="titlebar-text">OrkWorks</span>
        </div>
        {trial?.indicator}
        {workspace && workspaceHistoryDiagnostic && (
          <span className="titlebar-history-warning" role="alert" title={workspaceHistoryDiagnostic.message}>
            Workspace history unavailable
          </span>
        )}
      </div>
      {showWorkspacePicker && (
        <div className="workspace-picker-screen">
          <section
            className={showPickerConnecting ? "workspace-picker-card workspace-picker-card--connecting" : "workspace-picker-card"}
            aria-label="Workspace picker"
            tabIndex={-1}
            ref={focusWorkspacePicker}
          >
            {showPickerConnecting ? (
              <WorkspacePickerConnecting pendingWorkspacePath={pendingWorkspacePath} />
            ) : (
              <>
                {backendStatus !== "picker" && (
                  <p className="workspace-picker-status-note" role="status" aria-live="polite">
                    {backendStatus}
                  </p>
                )}
                {(workspaceHistoryDiagnostic || workspaceSwitchDiagnostic) && (
                  <div className="workspace-picker-alerts">
                    {workspaceHistoryDiagnostic && (
                      <div
                        className="workspace-picker-alert workspace-picker-alert--warn"
                        role="alert"
                        title={workspaceHistoryDiagnostic.message}
                      >
                        <span className="workspace-picker-alert-text">Workspace history unavailable</span>
                      </div>
                    )}
                    {workspaceSwitchDiagnostic && (
                      <div
                        className="workspace-picker-alert workspace-picker-alert--error"
                        role="alert"
                        title={workspaceSwitchDiagnostic}
                      >
                        <span className="workspace-picker-alert-text">Workspace switch needs attention</span>
                        <button
                          className="ui-button ui-button--sm ui-button--secondary workspace-picker-alert-action"
                          type="button"
                          onClick={handleRetryBackend}
                        >
                          Retry
                        </button>
                      </div>
                    )}
                  </div>
                )}
                <WorkspaceHistoryList
                  currentWorkspacePath={null}
                  allowGettingStarted={backendStatus === "picker" && !workspaceHistoryDiagnostic}
                  isSwitching={isSwitchingWorkspace}
                  onOpenPath={handleOpenRememberedWorkspace}
                  onOpenOtherFolder={handleOpenWorkspace}
                  onError={handleWorkspaceHistoryError}
                />
              </>
            )}
          </section>
        </div>
      )}
      {workspace && backendStatus === "connected" && sessionAdmissionEnabled && !isSwitchingWorkspace && (
        <WorkspaceHookNotice
          key={JSON.stringify([shellNavigation.workspaceGeneration, activeHarnessIds])}
          activeHarnessIds={activeHarnessIds}
          settingsOpen={settingsOpen}
          onOpenSettings={() => void openSettings("tools")}
        />
      )}
      {workspace && backendStatus === "connected" && sessionAdmissionEnabled && !isSwitchingWorkspace && sessionsSourceStatus === "ready" && (
        <PeonHealthNotice
          key={`peon-health-${shellNavigation.workspaceGeneration}`}
          sessions={sessions}
          settingsOpen={settingsOpen}
          onReview={() => void openSettings("providers")}
        />
      )}
      {workspace && backendStatus === "connected" && sessionAdmissionEnabled && !isSwitchingWorkspace && !settingsOpen && (
        <ProviderPermissionNotice taskmasterHistory={taskmasterHistory} key={shellNavigation.workspaceGeneration} onReview={() => void openSettings("providers")} />
      )}
      {!showWorkspacePicker && <ShellPreferencesNotice migrationNotice={shellMigrationNotice} needsRebuild={shellNeedsRebuild}
        dismissMigrationNotice={dismissMigrationNotice} onCommand={requestShellCommand} />}
      {!showWorkspacePicker && navigationDiagnostic && <div className="shell-preferences-notice" role="alert">
        <span>{isRebuildableNavigationDiagnostic(navigationDiagnostic)
          ? "Saved navigation could not be read. The current view remains available; rebuild requires confirmation."
          : "Navigation could not be saved or restored. The current view remains available."}</span>
        {isRebuildableNavigationDiagnostic(navigationDiagnostic) &&
          <button type="button" data-rebuild-navigation disabled={navigationRebuilding} onClick={() => void rebuildNavigation()}>Rebuild navigation…</button>}
      </div>}
      <ApplicationShell
        inert={showWorkspacePicker}
        workspace={{
          info: workspace,
          control: workspaceControl,
          generation: shellNavigation.workspaceGeneration,
          isSwitching: isSwitchingWorkspace,
          backendStatus,
          onOpen: handleOpenWorkspace,
          onBackendUnavailable: handleBackendUnavailable,
          onRetryBackend: handleRetryBackend,
        }}
        sessions={{
          items: shownSessions,
          sourceStatus: sessionsSourceStatus,
          alertNavigationBlocked: gettingStartedOpen || settingsOpen || fixRequest !== null || noProvidersPrompt,
          activeId: activeSessionId,
          unreadIds: unreadState.unreadIds,
          acknowledgedIds: unreadState.acknowledgedIds,
          harnesses,
          resumeTick,
          resumingIds: resumingSessionIds,
          onSelect: handleSelectSession,
          onAction: handleSessionAction,
          onRemoveManagedWorktree: handleRemoveManagedWorktree,
          onResume: handleResumeSession,
          onRowResume: handleRowResumeSession,
          onContinueInFreshSession: handleContinueInFreshSession,
          onApplyDebugAttention: handleApplyDebugAttention,
          onTitleUpdated: () => { void refreshSessions(); },
          onFocusTerminal: handleFocusTerminal,
        }}
        navigation={{
          controller: shellNavigationController,
          centralSurface: shellNavigation.centralSurface,
          inspector: shellNavigation.inspector,
          visibleSubjectId: navigationSnapshot.visibleSubjectId,
          focusTarget: shellNavigation.focusTarget,
          onInspect: handleInspect,
        }}
        review={{
          content: activeSessionId ? <ReviewPanel key={`${shellNavigation.workspaceGeneration}-${activeSessionId}-${visibleReviewDocument?.kind ?? "legacy"}`}
            sessionId={activeSessionId} content={visibleReviewDocument?.content ?? null}
            documentIdentity={buildReviewDocumentIdentity(visibleReviewDocument)}
            loading={reviewEnrichmentPending || review.loading || isSwitchingWorkspace}
            error={!reviewEnrichmentPending && review.error} changed={review.changed} canRequest={sessionAdmissionEnabled && isSessionAlive(activeSession)}
            availableSteps={activeSession?.planDocuments?.steps.filter(step => step.available).map(step => step.kind)}
            onSelectStep={openReview}
            onRefresh={refreshReview} onRequest={id => requestIndependentReview(id, visibleReviewDocument?.kind, visibleReviewDocument?.selectionId)} /> : null,
          loading: review.loading,
          error: review.error,
          onOpen: openReview,
          onSelectPlan: selectTerminalPlan,
          onRequestPlanReview: requestIndependentReview,
          onClose: closeReview,
        }}
        preview={{
          state: visiblePreview,
          onOpen: openDocumentPreview,
          onRefresh: refreshDocumentPreview,
          onOpenReview: openPreviewInReview,
          onClear: () => shellNavigationController.clearDocumentPreview(),
        }}
        composer={{
          content: showNewSession && continuationSeed?.transferSource ? <WorktreeTransfer
            key={`${shellNavigation.workspaceGeneration}:${continuationSeed.predecessorSessionId}`}
            seed={continuationSeed} source={continuationSeed.transferSource} sessions={shownSessions}
            workspace={workspace?.workspaceIdentity ?? ""} harnesses={filteredHarnesses} runtime={providerRuntime}
            stop={handleSessionAction} start={handleConfirmNewSession} cancel={() => requestShellCommand("cancel-new-session")} />
            : showNewSession ? <NewSessionDialog
            workspacePath={workspace?.workspaceIdentity ?? ""}
            workspaceDisplayPath={workspace?.path}
            key={`${shellNavigation.workspaceGeneration}:${continuationSeed?.predecessorSessionId ?? recommendationSeed?.key ?? "new"}`}
            harnesses={filteredHarnesses} providerRuntime={providerRuntime}
            continuationSeed={continuationSeed}
            capacitySessions={shownSessions}
            recommendationSeed={recommendationSeed}
            recovery={buildComposerRecoveryProps(Boolean(continuationSeed || recommendationSeed), draftRecovery, creationScope)}
            harnessListStatus={harnessListStatus}
            onRetryHarnessList={refreshHarnesses}
            onOpenCodingTools={() => void openSettings("tools")}
            onOpenUsage={trigger => void openSettings("tools", trigger)}
            onConfirm={handleConfirmNewSession} onCancel={() => requestShellCommand("cancel-new-session")} /> : null,
          onCreate: handleCreateSession,
          onCancel: cancelNewSession,
        }}
        recommendations={{
          canFixWithAi: sessionAdmissionEnabled && fixTargetSessions.length > 0,
          taskmasterReady: sessionAdmissionEnabled,
          onOpen: handleOpenRecommendation,
          onFixWithAi: handleFixWithAi,
          onDraftInNewSession: handleDraftRecommendationInNewSession,
          onRunCleanup: handleRunCleanup,
        }}
        preferences={{
          value: shellPreferences,
          jumpToSessionShortcut: settings?.hotkeys?.jumpToSession,
          debugSettings: settings?.debug ?? { showSessionIds: false, rendererHealthLogMs: 0 },
          desktopSessionNotifications: settings?.desktopSessionNotifications,
          onChange: changeShellPreferences,
          onReset: resetShellPreferences,
          onOpenSettings: section => openSettings(section ?? "tools"),
        }}
      />
      {showBackendRecovery && (
        <div className="backend-recovery-backdrop" role="alert">
          <section className="backend-recovery-card">
            <h1>{backendRecovery.heading}</h1>
            <p>{backendRecovery.message}</p>
            <button type="button" className="backend-recovery-button" onClick={handleRetryBackend}>
              Retry
            </button>
          </section>
        </div>
      )}
      {fixRequest && fixRecommendation && (
        <FixWithAiDialog
          {...fixWithAiDialogPresentation(fixRecommendation)}
          unverifiedAdvice={isUnverifiedAdvice(fixRecommendation)}
          targetSessions={fixTargetOptions}
          initialTargetSessionId={fixRequest.defaultTargetSessionId}
          onConfirm={handleConfirmFixWithAi}
          onCancel={() => setFixRequest(null)}
        />
      )}
      {settingsOpen && settings && (
        <SettingsModal
          initialSection={settingsSection}
          sessions={sessions}
          sessionsSourceStatus={sessionsSourceStatus}
          focusUsage={settingsUsageOpener !== undefined}
          returnFocusTo={settingsUsageOpener}
          initialSettings={settings}
          currentWorkspacePath={workspace?.workspaceIdentity ?? workspace?.path ?? null}
          workspaceGeneration={permissionGeneration}
          sessionTrial={trial?.settings}
          taskmasterHistory={taskmasterHistory}
          updateStatus={updateState.status}
          updateCurrentVersion={updateState.currentVersion}
          updateChannel={updateState.channel}
          onCheckForUpdates={() => void checkForUpdates()}
          onDownloadUpdate={() => void downloadUpdate()}
          harnesses={harnesses}
          documentRevision={harnessDocumentRevision}
          onRefreshHarnesses={refreshHarnesses}
          activeHarnessIds={activeHarnessIds}
          providerRuntime={settingsRuntime}
          onSectionChange={setSettingsSection}
          onClose={() => {
            setSettingsOpen(false);
            setSettingsUsageOpener(undefined);
          }}
          onSaved={(nextSettings) => setSettings(current => ({ ...nextSettings, desktopSessionNotifications: current?.desktopSessionNotifications }))}
          onSaveActiveHarnesses={handleSaveActiveHarnesses}
          onSaveDesktopSessionNotifications={saveDesktopSessionNotifications}
        />
      )}
      {gettingStartedOpen && (
        <ModalBackdrop className="new-session-backdrop" labelledBy="getting-started-help-title" focusOnOpen="button"
          dismissOnBackdrop onCancel={() => setGettingStartedOpen(false)}>
          <div className="new-session-dialog">
            <div className="new-session-body">
              <GettingStarted titleId="getting-started-help-title" />
            </div>
            <footer className="new-session-footer">
              <button type="button" className="ui-button ui-button--md ui-button--primary"
                onClick={() => setGettingStartedOpen(false)}>Close</button>
            </footer>
          </div>
        </ModalBackdrop>
      )}
      {noProvidersPrompt && !settingsOpen && (
        <ModalBackdrop className="new-session-backdrop" labelledBy="no-coding-tools-title" describedBy="no-coding-tools-description" onCancel={() => setNoProvidersPrompt(false)}>
          <section className="new-session-dialog">
            <header className="new-session-header">
              <h2 id="no-coding-tools-title">No active coding tools</h2>
            </header>
            <div className="new-session-body">
              <p id="no-coding-tools-description">No coding tools are active in this workspace. Open settings to enable at least one.</p>
            </div>
            <footer className="new-session-footer">
              <button type="button" className="new-session-cancel" onClick={() => setNoProvidersPrompt(false)}>Later</button>
              <button type="button" className="new-session-confirm" onClick={() => { setNoProvidersPrompt(false); openSettings(); }}>Open Settings</button>
            </footer>
          </section>
        </ModalBackdrop>
      )}
    </div>
  );
}

export default App;
