import { startWorkspaceUpdates } from "./workspaceUpdates.ts";
import { publishWorkspaceUpdateSignal } from "./workspaceUpdateSignals.ts";
import { isHistoricalSession } from "./sessionRuntimeState.ts";
import {
  sessionAction as apiSessionAction,
  removeManagedWorktree as apiRemoveManagedWorktree,
  type ManagedWorktreeRemoveResult,
  type PreservedWorktreeNotice,
  type SessionAction,
  CreateSessionError,
  createSession as apiCreateSession,
  listSessions as apiListSessions,
  negotiateTerminalColorMode,
  resumeSession as apiResumeSession,
  setActiveWorkspaceSession as apiSetActiveWorkspaceSession,
  setWorkspace as apiSetWorkspace,
  type SessionInfo,
  type ResumeStrategy,
  type WorkspaceInfo,
} from "./api.ts";
import type { CreateSessionOptions } from "./harnessTypes.ts";
import type { CreationReceiptOutcome } from "./creationDraftRecovery.ts";
import { resolvePendingCreates, trackPendingCreate } from "./pendingCreate.ts";
import { browserScheduler, startSessionPolling, type PollScheduler } from "./sessionPolling.ts";
import { mergeSessionsById } from "./sessionSort.ts";
import { startupFailureMessage } from "./startupDiagnostics.ts";

export interface WorkspaceSessionControllerDeps {
  getBackendUrl: () => Promise<string>;
  startUpdates?: typeof startWorkspaceUpdates;
  setWorkspace: typeof apiSetWorkspace;
  listSessions: typeof apiListSessions;
  negotiateTerminalColorMode: typeof negotiateTerminalColorMode;
  createSession: typeof apiCreateSession;
  resumeSession: typeof apiResumeSession;
  sessionAction: typeof apiSessionAction;
  removeManagedWorktree: typeof apiRemoveManagedWorktree;
  setActiveWorkspaceSession: typeof apiSetActiveWorkspaceSession;
  pruneTerminals: (keepLiveSessionIds: ReadonlySet<string>) => void;
  disposeTerminal: (id: string) => void;
}

type SessionListSource = "fallback" | "workspace" | "post-action" | "explicit";

const RECONNECT_GRACE_MS = 1_500;

export interface ControllerError {
  key: string;
  message: string;
}

export interface WorkspaceSessionControllerOptions {
  deps?: Partial<WorkspaceSessionControllerDeps>;
  scheduler?: PollScheduler;
  pollDelayMs?: number;
  initialAdmissionEnabled?: boolean;
  onWorkspace?: (workspace: WorkspaceInfo | null) => void;
  onSessionSourceStatus?: (status: "loading" | "ready" | "unavailable") => void;
  onResumingSessions?: (ids: ReadonlySet<string>) => void;
  onSessions?: (sessions: readonly SessionInfo[]) => void;
  onActiveSession?: (id: string | null, cause?: { deliberate?: boolean }) => void;
  onError?: (error: ControllerError) => void;
}

export interface WorkspaceSessionController {
  setAdmissionEnabled(enabled: boolean): void;
  isAdmissionEnabled(): boolean;
  captureAdmission(): number | null;
  isAdmissionCurrent(token: number): boolean;
  setPollingEnabled(enabled: boolean): void;
  openWorkspace(path: string): Promise<void>;
  adoptRestoredWorkspace(workspace: WorkspaceInfo | null): Promise<void>;
  refreshSessions(): Promise<readonly SessionInfo[] | null>;
  /** Rejects current request failures with a user-facing message. Returns false if superseded. */
  createSession(options: CreateSessionOptions, shouldSelect?: () => boolean, observeReceipt?: (outcome: CreationReceiptOutcome) => void): Promise<boolean>;
  resumeSession(id: string, strategy?: ResumeStrategy): Promise<void>;
  submitActiveSession(id: string, admissionToken?: number | null): Promise<boolean>;
  rememberActiveSession(id: string): Promise<boolean>;
  selectSession(id: string): boolean;
  /** Selects a session that may be missing from the live list of a SQLite workspace. */
  openPastSession(id: string): Promise<boolean>;
  /** The session must be read before it can be shown: use `openPastSession`. */
  isUnlistedPastSession(id: string): boolean;
  sessionAction(id: string, action: SessionAction, token: string): Promise<PreservedWorktreeNotice | void>;
  removeManagedWorktree(id: string, token: string): Promise<ManagedWorktreeRemoveResult | void>;
  dispose(): void;
}

const defaultDeps: WorkspaceSessionControllerDeps = {
  getBackendUrl: () => window.orkworks.getBackendUrl(),
  setWorkspace: apiSetWorkspace,
  listSessions: apiListSessions,
  negotiateTerminalColorMode,
  createSession: apiCreateSession,
  resumeSession: apiResumeSession,
  sessionAction: apiSessionAction,
  removeManagedWorktree: apiRemoveManagedWorktree,
  setActiveWorkspaceSession: apiSetActiveWorkspaceSession,
  pruneTerminals: () => {},
  disposeTerminal: () => {},
};

export function createWorkspaceSessionController(
  options: WorkspaceSessionControllerOptions = {},
): WorkspaceSessionController {
  const deps = { ...defaultDeps, startUpdates: typeof window !== "undefined" && typeof WebSocket !== "undefined" ? startWorkspaceUpdates : undefined, ...options.deps };
  let disposed = false;
  let admissionEnabled = options.initialAdmissionEnabled ?? true;
  let admissionGeneration = 0;
  let foregroundGeneration = 0;
  let createGeneration = 0;
  let selectionGeneration = 0;
  let pollingEpoch = 0;
  let sourceGeneration = 0;
  let refreshGeneration = 0;
  let synchronizationEnabled = false;
  let synchronizationEpoch = 0;
  let selectedWorkspace: WorkspaceInfo | null = null;
  let stream: ReturnType<typeof startWorkspaceUpdates> | null = null;
  let streamHealthy = false;
  let reconnectingForRefresh = false;
  let workspaceListRead: {
    foreground: number;
    source: number;
    result: Promise<readonly SessionInfo[] | null>;
  } | null = null;
  let workspaceGeneration = 0;
  let rememberVersion = 0;
  let activeSessionWrites = {
    admission: admissionGeneration,
    workspace: workspaceGeneration,
    tail: Promise.resolve(),
  };
  const pendingResumes = new Map<string, { superseded: boolean }>();
  function publishResumes(): void { options.onResumingSessions?.(new Set(pendingResumes.keys())); }
  function clearResumes(): void {
    if (!pendingResumes.size) return;
    pendingResumes.clear();
    publishResumes();
  }
  const pendingActions = new Set<string>();
  const pendingSnapshotActions = new Map<string, (list: readonly SessionInfo[]) => void>();
  let sessions: SessionInfo[] = [];
  let activeSessionId: string | null = null;
  let pendingRestoration: { id: string | null; foreground: number } | null = null;
  let lastResortAt = new Date(0);
  let pendingCreateIds: ReadonlySet<string> = new Set();
  const reportedErrors = new Set<string>();
  // The selected session when the last live list of a SQLite workspace left it out.
  // Its row is read separately, again whenever it may have changed.
  let pastRow: { id: string; isStale: boolean } | null = null;
  let pastRowRead: object | null = null;
  let pastRowChanges = 0;

  const publishError = (key: string, message: string): void => {
    if (disposed || reportedErrors.has(key)) return;
    reportedErrors.add(key);
    options.onError?.({ key, message });
  };

  const isCurrent = (token: number): boolean => !disposed && token === foregroundGeneration;

  function requireAdmission(): number {
    if (disposed || !admissionEnabled) throw new Error("Workspace transition is in progress");
    return admissionGeneration;
  }

  function isCurrentAdmission(token: number): boolean {
    return !disposed && admissionEnabled && token === admissionGeneration;
  }

  const isAdmissionCurrent = isCurrentAdmission;

  const publishSessions = (next: SessionInfo[]): void => {
    sessions = next;
    options.onSessions?.(next);
  };

  function reconcileCreateStartup(list: readonly SessionInfo[]): void {
    const resolution = resolvePendingCreates(pendingCreateIds, list);
    pendingCreateIds = resolution.ids;
    if (resolution.erroredIds.length > 0) {
      const failure = resolution.erroredSessions[0]?.startupFailure;
      publishError("create", startupFailureMessage(failure) ?? "Couldn't start a new session.");
    }
  }

  const isPaged = (): boolean => selectedWorkspace?.sessionReadProtocol === 2;

  function readSessions(baseUrl: string, selected: string | null): Promise<SessionInfo[]> {
    return selected !== null && isPaged() ? deps.listSessions(baseUrl, selected) : deps.listSessions(baseUrl);
  }

  /** Keeps the selected past session in a list that did not ask for it. */
  function withPastRow(list: readonly SessionInfo[], asked: string | null): readonly SessionInfo[] {
    const id = activeSessionId;
    const wasStale = pastRow?.id === id && pastRow.isStale;
    pastRow = null;
    const listed = list.find(session => session.id === id);
    if (!isPaged() || id === null || (listed && !isHistoricalSession(listed))) return list;
    if (asked === id) {
      if (listed) pastRow = { id, isStale: false };
      return list;
    }
    const row = sessions.find(session => session.id === id);
    if (!row) return list;
    pastRow = { id, isStale: wasStale || !isHistoricalSession(row) };
    if (pastRow.isStale) void refreshPastRow();
    return [...list, row];
  }

  /** An action changed the session, so its row must be read again. */
  function markPastRowStale(id: string): void {
    if (pastRow?.id !== id) return;
    pastRow.isStale = true;
    pastRowChanges++;
  }

  async function refreshPastRow(): Promise<void> {
    if (pastRowRead || !pastRow) return;
    const { id } = pastRow;
    const workspace = workspaceGeneration;
    const changes = pastRowChanges;
    const read = pastRowRead = {};
    let list: readonly SessionInfo[] | null = null;
    try {
      list = await deps.listSessions(await deps.getBackendUrl(), id);
    } catch { /* The next list tries again. */ }
    if (pastRowRead !== read) return;
    pastRowRead = null;
    if (!list || disposed || workspace !== workspaceGeneration || !pastRow) return;
    // Another session was chosen, or an action settled, while this read was under way.
    if (pastRow.id !== id || changes !== pastRowChanges) {
      if (pastRow.isStale) await refreshPastRow();
      return;
    }
    const row = list.find(session => session.id === id);
    pastRow = { id, isStale: !!row && !isHistoricalSession(row) };
    if (row) reconcileCreateStartup([row]);
    const others = sessions.filter(session => session.id !== id);
    publishSessions(row ? [...others, row] : others);
  }

  function acceptSessionList(received: readonly SessionInfo[], asked: string | null = null): SessionInfo[] {
    const list = withPastRow(received, asked);
    deps.pruneTerminals(new Set(list.filter((session) => !isHistoricalSession(session)).map((session) => session.id)));
    reconcileCreateStartup(list);

    const [next, nextLastResortAt] = mergeSessionsById(sessions, list, lastResortAt, new Date());
    lastResortAt = nextLastResortAt;
    publishSessions(next);
    options.onSessionSourceStatus?.("ready");
    reportedErrors.clear();
    // Either REST or the stream can deliver the first authoritative list.
    // Consume restoration once, without replacing intervening user navigation.
    const restoration = pendingRestoration;
    pendingRestoration = null;
    if (restoration && isCurrent(restoration.foreground)) {
      const match = next.find(session => session.id === restoration.id);
      if (match && !isHistoricalSession(match)) {
        activeSessionId = match.id;
        options.onActiveSession?.(match.id);
      }
    }
    for (const [key, reconcile] of pendingSnapshotActions) {
      pendingSnapshotActions.delete(key);
      reconcile(next);
    }
    return next;
  }

  function requestWorkspaceList(foreground: number): Promise<readonly SessionInfo[] | null> {
    const source = sourceGeneration;
    const refresh = refreshGeneration;
    // Reserve the first read before notifying consumers that can enable fallback.
    // Start it after those callbacks so loading and selection publish first.
    const result = Promise.resolve().then(() =>
      isCurrent(foreground) && source === sourceGeneration && refresh === refreshGeneration
        ? requestSessionList("workspace")
        : null);
    workspaceListRead = { foreground, source, result };
    const clear = () => {
      if (workspaceListRead?.result === result) workspaceListRead = null;
    };
    void result.then(clear, clear);
    return result;
  }

  async function refreshSessions({
    resyncConnecting = false,
  }: { resyncConnecting?: boolean } = {}): Promise<readonly SessionInfo[] | null> {
    const source = resyncConnecting ? "post-action" : "explicit";
    const updates = streamHealthy || resyncConnecting ? stream : null;
    const hadReconnectGrace = cancelReconnectGrace();
    if (!updates) {
      const refresh = requestSessionList(source);
      if (hadReconnectGrace) startFallback(refresh);
      return refresh;
    }

    // resync synchronously reports the socket as unhealthy. Its explicit read
    // can serve as the first fallback poll while the replacement connects.
    reconnectingForRefresh = true;
    try {
      updates.resync();
    } finally {
      reconnectingForRefresh = false;
    }
    const refresh = requestSessionList(source);
    startFallback(refresh);
    return refresh;
  }

  async function requestSessionList(
    source: SessionListSource,
    epoch?: number,
  ): Promise<readonly SessionInfo[] | null> {
    const allowDuringTransition = source === "workspace";
    const admissionToken = admissionGeneration;
    if (!allowDuringTransition && !admissionEnabled) return null;
    const token = foregroundGeneration;
    const sourceToken = sourceGeneration;
    const request = ++refreshGeneration;
    const canPublish = () => request === refreshGeneration && sourceToken === sourceGeneration && isCurrent(token)
      && (allowDuringTransition || isCurrentAdmission(admissionToken))
      && (epoch === undefined || epoch === pollingEpoch);
    try {
      const baseUrl = await deps.getBackendUrl();
      if (allowDuringTransition && !canPublish()) return null;
      if (import.meta.env?.DEV) console.debug("[session-list] GET /sessions", source);
      const selected = activeSessionId;
      const list = await readSessions(baseUrl, selected);
      if (!canPublish()) return null;

      return acceptSessionList(list, selected);
    } catch {
      if (canPublish()) options.onSessionSourceStatus?.("unavailable");
      return null;
    }
  }

  const scheduler = options.scheduler ?? (typeof window === "undefined"
    ? { set: () => 0, clear: () => {} }
    : browserScheduler);
  let stopPolling: (() => void) | null = null;
  let reconnectGrace: { timer?: unknown } | null = null;

  function cancelReconnectGrace(): boolean {
    if (!reconnectGrace) return false;
    scheduler.clear(reconnectGrace.timer);
    reconnectGrace = null;
    return true;
  }

  function stopFallback(): void {
    cancelReconnectGrace();
    pollingEpoch++; stopPolling?.(); stopPolling = null;
  }
  function startFallback(initialRefresh?: Promise<unknown>, deferForReconnect = false): void {
    if (disposed || !synchronizationEnabled || !admissionEnabled || streamHealthy ||
        reconnectingForRefresh || stopPolling || reconnectGrace) return;

    if (deferForReconnect) {
      const grace: { timer?: unknown } = {};
      reconnectGrace = grace;
      grace.timer = scheduler.set(() => {
        if (reconnectGrace !== grace) return;
        reconnectGrace = null;
        startFallback();
      }, RECONNECT_GRACE_MS);
      return;
    }

    const startup = workspaceListRead;
    const firstRead = initialRefresh ?? (startup?.foreground === foregroundGeneration
      && startup.source === sourceGeneration ? startup.result : undefined);
    const epoch = ++pollingEpoch;
    stopPolling = startSessionPolling(
      () => requestSessionList("fallback", epoch),
      options.pollDelayMs, scheduler, firstRead,
    );
  }
  function setPollingEnabled(enabled: boolean): void {
    if (disposed) return;
    if (!enabled || !admissionEnabled) {
      synchronizationEnabled = false;
      synchronizationEpoch++; sourceGeneration++;
      streamHealthy = false;
      const old = stream; stream = null; old?.dispose();
      if (selectedWorkspace) publishWorkspaceUpdateSignal(selectedWorkspace.workspaceIdentity, false);
      stopFallback();
      return;
    }
    synchronizationEnabled = true;
    startFallback();
    if (!stream && deps.startUpdates && selectedWorkspace) {
      const selected = selectedWorkspace, epoch = synchronizationEpoch;
      const current = () => !disposed && synchronizationEnabled && epoch === synchronizationEpoch && selectedWorkspace === selected;
      stream = deps.startUpdates({
        workspacePath: selected.workspaceIdentity, isPaged: isPaged(), getBackendUrl: deps.getBackendUrl,
        onHealthy(healthy) {
          if (!current()) return;
          const reconnectingWithRows = streamHealthy && sessions.length > 0;
          streamHealthy = healthy;
          if (healthy) { sourceGeneration++; stopFallback(); }
          else startFallback(undefined, reconnectingWithRows);
          publishWorkspaceUpdateSignal(selected.workspaceIdentity, healthy);
        },
        onSessions(list) {
          if (!current() || !streamHealthy) return;
          // A newer pushed snapshot supersedes REST reads started even after
          // this socket became healthy, not only reads from fallback polling.
          sourceGeneration++;
          acceptSessionList(list);
        },
        onRecommendationsInvalidated() { if (current()) publishWorkspaceUpdateSignal(selected.workspaceIdentity); },
      });
    }
  }

  function setAdmissionEnabled(enabled: boolean): void {
    if (disposed || admissionEnabled === enabled) return;
    admissionEnabled = enabled;
    admissionGeneration += 1;
    foregroundGeneration += 1;
    if (!enabled) {
      clearResumes();
      pendingSnapshotActions.clear();
      options.onSessionSourceStatus?.("unavailable");
      setPollingEnabled(false);
    }
  }

  async function openWorkspace(path: string): Promise<void> {
    pendingRestoration = null;
    pendingSnapshotActions.clear();
    setPollingEnabled(false);
    selectedWorkspace = null;
    clearResumes();
    workspaceGeneration += 1;
    const token = ++foregroundGeneration;
    try {
      const baseUrl = await deps.getBackendUrl();
      const info = await deps.setWorkspace(baseUrl, path);
      if (!isCurrent(token)) return;
      selectedWorkspace = info;
      pendingRestoration = { id: info.lastActiveSessionId ?? null, foreground: token };
      const initialList = requestWorkspaceList(token);
      options.onWorkspace?.(info);
      activeSessionId = null;
      options.onActiveSession?.(null);
      publishSessions([]);
      options.onSessionSourceStatus?.("loading");
      if (synchronizationEnabled) setPollingEnabled(true);
      await initialList;
    } catch {
      if (isCurrent(token)) publishError("workspace", "Couldn't open workspace.");
    }
  }

  async function adoptRestoredWorkspace(workspace: WorkspaceInfo | null): Promise<void> {
    pendingSnapshotActions.clear();
    setPollingEnabled(false);
    selectedWorkspace = workspace;
    clearResumes();
    workspaceGeneration += 1;
    const token = ++foregroundGeneration;
    pendingCreateIds = new Set();
    pendingRestoration = workspace ? { id: workspace.lastActiveSessionId ?? null, foreground: token } : null;
    const initialList = workspace ? requestWorkspaceList(token) : null;
    reportedErrors.clear();
    activeSessionId = null;
    options.onActiveSession?.(null);
    publishSessions([]);
    options.onSessionSourceStatus?.("loading");
    options.onWorkspace?.(workspace);
    await initialList;
  }

  async function createSession(
    optionsForCreate: CreateSessionOptions,
    shouldSelect: () => boolean = () => true,
    observeReceipt?: (outcome: CreationReceiptOutcome) => void,
  ): Promise<boolean> {
    const admissionToken = requireAdmission();
    const workspaceToken = workspaceGeneration;
    const createToken = ++createGeneration;
    const token = ++foregroundGeneration;
    const ownsForeground = () => isCurrent(token) && isCurrentAdmission(admissionToken);
    let dispatched = false;
    const reportReceipt = (outcome: CreationReceiptOutcome) => {
      try { observeReceipt?.(outcome); } catch { /* Presentation observation does not own creation. */ }
    };
    try {
      const baseUrl = await deps.getBackendUrl();
      if (!ownsForeground()) return false;
      const colorModeRequest = deps.negotiateTerminalColorMode(baseUrl);
      const terminalColor = colorModeRequest && await colorModeRequest;
      // A newer create supersedes this request. Unrelated row actions only fence its receipt.
      if (createToken !== createGeneration || workspaceToken !== workspaceGeneration || !isCurrentAdmission(admissionToken)) return false;
      const launchOptions = terminalColor ? { ...optionsForCreate, ...terminalColor } : optionsForCreate;
      dispatched = true;
      reportReceipt("unconfirmed");
      const created = await deps.createSession(baseUrl, launchOptions);
      if (typeof created?.id !== "string" || !created.id.trim()) {
        throw new CreateSessionError("Couldn't start a new session.");
      }
      reportReceipt("accepted");
      if (!ownsForeground()) return false;
      // A list started while creation was pending may not include this record.
      // Fence it before publishing so it cannot drop the card or prune its terminal.
      foregroundGeneration += 1;
      stream?.resync();
      pendingCreateIds = trackPendingCreate(pendingCreateIds, created.id);
      if (sessions.some((session) => session.id === created.id)) {
        // The list can observe the launch outcome before the pre-spawn receipt arrives.
        reconcileCreateStartup(sessions);
      } else {
        const [next, nextLastResortAt] = mergeSessionsById(sessions, [...sessions, created], lastResortAt, new Date());
        lastResortAt = nextLastResortAt;
        publishSessions(next);
      }
      if (shouldSelect()) {
        activeSessionId = created.id;
        options.onActiveSession?.(created.id);
      }
      return true;
    } catch (error) {
      if (dispatched && error instanceof CreateSessionError && error.reason === "workspace-conflict") {
        reportReceipt("workspace-unavailable");
      }
      if (!ownsForeground()) return false;
      const showLaunchDetails = optionsForCreate.initialImages?.length || optionsForCreate.worktreeMode === "new";
      if (error instanceof CreateSessionError || (showLaunchDetails && error instanceof Error)) throw error;
      throw new CreateSessionError("Couldn't start a new session.");
    }
  }

  async function resumeSession(id: string, strategy?: ResumeStrategy): Promise<void> {
    const admissionToken = requireAdmission();
    if (pendingResumes.has(id)) return;
    const operation = { superseded: false };
    const selection = selectionGeneration;
    const ownsResume = () => isCurrentAdmission(admissionToken) &&
      pendingResumes.get(id) === operation && !operation.superseded;
    pendingResumes.set(id, operation);
    publishResumes();
    pendingSnapshotActions.delete(`${workspaceGeneration}:${id}`);
    const token = ++foregroundGeneration;
    try {
      deps.disposeTerminal(id);
      const baseUrl = await deps.getBackendUrl();
      // Workspace replacement clears the reservation even if admission stays open.
      if (!ownsResume()) return;
      const colorModeRequest = deps.negotiateTerminalColorMode(baseUrl);
      const terminalColor = colorModeRequest && await colorModeRequest;
      if (!ownsResume()) return;
      const resumed = await (terminalColor
        ? deps.resumeSession(baseUrl, id, strategy, terminalColor)
        : deps.resumeSession(baseUrl, id, strategy));
      if (!ownsResume()) return;
      // Reads begun during resume can still carry the previous runtime.
      sourceGeneration++;
      stream?.resync();
      if (pastRow?.id === id) pastRow = null;
      publishSessions(sessions.some((session) => session.id === id)
        ? sessions.map((session) => session.id === id ? resumed : session)
        : [...sessions, resumed]);
      if (isCurrent(token) && selection === selectionGeneration) {
        activeSessionId = resumed.id;
        options.onActiveSession?.(resumed.id);
      }
    } catch (error) {
      if (!isCurrent(token) || !ownsResume()) return;
      publishError("resume", error instanceof Error ? error.message : "Couldn't resume session.");
      await refreshSessions();
    } finally {
      if (pendingResumes.get(id) === operation) {
        pendingResumes.delete(id);
        publishResumes();
      }
    }
  }

  function rememberActiveSession(id: string): Promise<boolean> {
    if (activeSessionId !== id) return Promise.resolve(false);
    const version = ++rememberVersion;
    return submitActiveSession(id, undefined, () => activeSessionId === id && version === rememberVersion);
  }

  async function submitActiveSession(id: string, expectedAdmissionToken?: number | null, shouldSubmit = () => true): Promise<boolean> {
    if (expectedAdmissionToken === null) return false;
    const admissionToken = expectedAdmissionToken ?? requireAdmission();
    const workspaceToken = workspaceGeneration;
    const current = () => isCurrentAdmission(admissionToken) && workspaceToken === workspaceGeneration;
    if (!current()) return false;
    if (activeSessionWrites.admission !== admissionToken || activeSessionWrites.workspace !== workspaceToken) {
      activeSessionWrites = { admission: admissionToken, workspace: workspaceToken, tail: Promise.resolve() };
    }

    // The sidecar remembers the last write it receives. Serialize dispatched writes;
    // only background selection saves may be skipped before dispatch.
    const result = activeSessionWrites.tail.then(async () => {
      if (!current() || !shouldSubmit()) return false;
      const baseUrl = await deps.getBackendUrl();
      if (!current() || !shouldSubmit()) return false;
      await deps.setActiveWorkspaceSession(baseUrl, id);
      return current();
    });
    activeSessionWrites.tail = result.then(() => undefined, () => undefined);
    return result;
  }

  function selectSession(id: string): boolean {
    if (disposed || !admissionEnabled) return false;
    selectionGeneration++;
    pendingRestoration = null;
    activeSessionId = id;
    options.onActiveSession?.(id);
    return true;
  }

  async function openPastSession(id: string): Promise<boolean> {
    if (sessions.some(session => session.id === id && !isHistoricalSession(session)) || !isPaged()) return selectSession(id);
    const admissionToken = requireAdmission();
    const workspaceToken = workspaceGeneration;
    const selection = ++selectionGeneration;
    const list = await deps.listSessions(await deps.getBackendUrl(), id);
    // A later choice, or another workspace, supersedes this one.
    if (selection !== selectionGeneration || workspaceToken !== workspaceGeneration || !isCurrentAdmission(admissionToken)) return false;
    const row = list.find(session => session.id === id);
    if (!row) throw new Error("This session is no longer saved.");
    pastRow = isHistoricalSession(row) ? { id, isStale: false } : null;
    // Keep live updates received during the read, but replace the previous history row.
    const live = sessions.filter(session => session.id !== id && !isHistoricalSession(session));
    publishSessions([...live, row]);
    return selectSession(id);
  }

  async function sessionAction(id: string, action: SessionAction, actionToken: string): Promise<PreservedWorktreeNotice | void> {
    const admissionToken = requireAdmission();
    const workspaceToken = workspaceGeneration;
    const pendingKey = `${workspaceToken}:${id}`;
    if (pendingActions.has(pendingKey)) throw new Error("A session action is already running.");
    pendingSnapshotActions.delete(pendingKey);
    pendingActions.add(pendingKey);
    const resume = pendingResumes.get(id);
    if (resume) resume.superseded = true;
    foregroundGeneration += 1;
    const current = () => isCurrentAdmission(admissionToken) && workspaceToken === workspaceGeneration;
    let targetDisposed = false;
    const disposeDeletedRow = () => {
      if (targetDisposed) return;
      targetDisposed = true;
      deps.disposeTerminal(id);
      if (activeSessionId === id) {
        activeSessionId = null;
        options.onActiveSession?.(null, { deliberate: true });
      }
    };
    const reconcileMissingRow = (list: readonly SessionInfo[] | null) => {
      // The live list of a SQLite workspace says nothing about a session that ended.
      if (isPaged() && activeSessionId !== id) return;
      if (current() && list !== null && !list.some(session => session.id === id)) disposeDeletedRow();
    };
    const refreshAfterAction = () => {
      // Neither a poll nor a still-connecting socket captured before the
      // mutation settled may consume its post-action reconciliation.
      sourceGeneration++;
      // The stream may replace the REST refresh. Complete cleanup from the first
      // post-action authoritative list, including after a failed/partial mutation.
      pendingSnapshotActions.set(pendingKey, reconcileMissingRow);
      markPastRowStale(id);
      return refreshSessions({ resyncConnecting: true });
    };
    try {
      const baseUrl = await deps.getBackendUrl();
      if (!current()) return;
      const notice = await deps.sessionAction(baseUrl, id, action, actionToken);
      if (!current()) return;
      if (action === "delete") {
        disposeDeletedRow();
        const remaining = sessions.filter((session) => session.id !== id);
        if (remaining.length !== sessions.length) publishSessions(remaining);
      }
      reconcileMissingRow(await refreshAfterAction());
      return notice;
    } catch (error) {
      if (!current()) return;
      const refreshed = await refreshAfterAction();
      if (!current()) return;
      reconcileMissingRow(refreshed);
      throw error;
    } finally {
      pendingActions.delete(pendingKey);
    }
  }

  async function removeManagedWorktree(id: string, actionToken: string): Promise<ManagedWorktreeRemoveResult | void> {
    const admissionToken = requireAdmission();
    const workspaceToken = workspaceGeneration;
    const workspaceIdentity = selectedWorkspace?.workspaceIdentity ?? selectedWorkspace?.path ?? "";
    if (!workspaceIdentity) throw new Error("Open a workspace before removing a managed worktree.");
    const pendingKey = `${workspaceToken}:${id}`;
    if (pendingActions.has(pendingKey)) throw new Error("A session action is already running.");
    pendingActions.add(pendingKey);
    foregroundGeneration += 1;
    const current = () => isCurrentAdmission(admissionToken) && workspaceToken === workspaceGeneration;
    const refreshAfterRemove = () => {
      sourceGeneration++;
      markPastRowStale(id);
      return refreshSessions({ resyncConnecting: true });
    };
    try {
      const result = await deps.removeManagedWorktree(workspaceIdentity, id, actionToken);
      if (!current()) return;
      await refreshAfterRemove();
      return result;
    } catch (error) {
      if (current()) {
        await refreshAfterRemove();
        if (current()) throw error;
      }
    } finally {
      pendingActions.delete(pendingKey);
    }
  }

  function dispose(): void {
    if (disposed) return;
    setPollingEnabled(false);
    pendingSnapshotActions.clear();
    clearResumes();
    disposed = true;
    foregroundGeneration += 1;
    pollingEpoch += 1;
    stopPolling?.();
    stopPolling = null;
  }

  return {
    setAdmissionEnabled,
    isAdmissionEnabled: () => admissionEnabled && !disposed,
    captureAdmission: () => admissionEnabled && !disposed ? admissionGeneration : null,
    isAdmissionCurrent,
    setPollingEnabled,
    openWorkspace,
    adoptRestoredWorkspace,
    refreshSessions,
    createSession,
    resumeSession,
    submitActiveSession,
    rememberActiveSession,
    selectSession,
    openPastSession,
    isUnlistedPastSession: id => isPaged() && !sessions.some(session => session.id === id),
    sessionAction,
    removeManagedWorktree,
    dispose,
  };
}
