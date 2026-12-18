import type { PlanDocumentKind, SessionInfo, WorkspaceInfo } from "./api.ts";
import type {
  BackendLifecycleEvent,
  LastCentralSurface,
  ShellMemoryDiagnostic,
  ShellMemoryRebuildResult,
  ShellMemoryResult,
  WorkspaceNavigationView,
} from "./orkworksWindow";
import { isSessionAlive } from "./sessionRuntimeState.ts";

export type CentralSurface =
  | { kind: "terminal"; sessionId: string | null }
  | { kind: "review"; sessionId: string; artifactId: string };

export type TemporaryUtilityDestination =
  | "sessions"
  | "changes"
  | "details"
  | "document"
  | "actions"
  | "recommendations"
  | "skills";

export type InspectorDestination = Exclude<TemporaryUtilityDestination, "sessions">;

export type ShellCommand =
  | "sessions"
  | "terminal"
  | "new-session"
  | "jump-to-session"
  | "jump-to-next-attention-session"
  | "cancel-new-session"
  | "reset-layout"
  | "review"
  | "next-action"
  | InspectorDestination;

export type ShellCommandHandler = (command: ShellCommand, reveal?: boolean) => void;

export type InspectedSubject =
  | { kind: "session"; sessionId: string }
  | { kind: "artifact"; sessionId: string; artifactId: string }
  | { kind: "workspace"; workspaceKey: string }
  | { kind: "personal" };

export function resolveInspectorSubject(
  destination: InspectorDestination,
  activeSessionId: string | null,
  workspaceKey: string | null,
): InspectedSubject | null {
  if ((destination === "details" || destination === "document" || destination === "changes") && activeSessionId) {
    return { kind: "session", sessionId: activeSessionId };
  }
  if (destination === "skills" && !workspaceKey) return { kind: "personal" };
  return workspaceKey ? { kind: "workspace", workspaceKey } : null;
}

export type FocusTarget =
  | { kind: "sessions" }
  | { kind: "terminal"; sessionId: string }
  | { kind: "review"; sessionId: string; artifactId: string }
  | { kind: "inspector"; destination: InspectorDestination };

export type ReturnDescriptor = {
  surface: "terminal";
  sessionId: string;
  focusTarget: FocusTarget;
};

export interface ShellNavigationState {
  workspaceGeneration: number;
  activeSessionId: string | null;
  centralSurface: CentralSurface;
  inspector: InspectorDestination | null;
  inspectedSubject: InspectedSubject | null;
  focusTarget: FocusTarget;
  returnTarget: ReturnDescriptor | null;
  inspectorReturnFocus: FocusTarget | null;
  visibleFallbackReason: string | null;
}

export type ShellNavigationEvent =
  | { type: "session-selected"; sessionId: string; generation: number }
  | { type: "review-opened"; sessionId: string; artifactId: string; generation: number }
  | { type: "review-closed"; generation: number }
  | {
      type: "inspector-opened";
      destination: InspectorDestination;
      subject: InspectedSubject;
      generation: number;
    }
  | { type: "inspector-closed"; generation: number }
  | { type: "workspace-generation-changed"; generation: number }
  | { type: "session-restored"; sessionId: string | null; generation: number }
  | {
      type: "target-missing";
      target:
        | { kind: "session"; sessionId: string }
        | { kind: "artifact"; sessionId: string; artifactId: string };
      reason: string | null;
      generation: number;
    }
  | {
      type: "preferences-restored";
      surface: "terminal" | "review";
      artifactId: string | null;
      generation: number;
    };

export function createShellNavigationState(options: {
  workspaceGeneration: number;
  activeSessionId: string | null;
}): ShellNavigationState {
  return {
    workspaceGeneration: options.workspaceGeneration,
    activeSessionId: options.activeSessionId,
    centralSurface: { kind: "terminal", sessionId: options.activeSessionId },
    inspector: null,
    inspectedSubject: null,
    focusTarget: options.activeSessionId
      ? { kind: "terminal", sessionId: options.activeSessionId }
      : { kind: "sessions" },
    returnTarget: null,
    inspectorReturnFocus: null,
    visibleFallbackReason: null,
  };
}

function isCurrentGeneration(state: ShellNavigationState, generation: number): boolean {
  return generation === state.workspaceGeneration;
}

function terminalFocus(sessionId: string | null): FocusTarget {
  return sessionId ? { kind: "terminal", sessionId } : { kind: "sessions" };
}

function centralSurfaceFocus(surface: CentralSurface): FocusTarget {
  if (surface.kind === "terminal") return terminalFocus(surface.sessionId);
  return { kind: "review", sessionId: surface.sessionId, artifactId: surface.artifactId };
}

function resetToTerminalState(
  state: ShellNavigationState,
  activeSessionId: string | null,
  overrides: Partial<Pick<
    ShellNavigationState,
    "workspaceGeneration" | "centralSurface" | "focusTarget" | "visibleFallbackReason"
  >> = {},
): ShellNavigationState {
  return {
    ...state,
    activeSessionId,
    centralSurface: { kind: "terminal", sessionId: activeSessionId },
    inspector: null,
    inspectedSubject: null,
    focusTarget: terminalFocus(activeSessionId),
    returnTarget: null,
    inspectorReturnFocus: null,
    visibleFallbackReason: null,
    ...overrides,
  };
}

function subjectMatchesTarget(
  subject: InspectedSubject | null,
  target: Extract<ShellNavigationEvent, { type: "target-missing" }>["target"],
): boolean {
  if (!subject) return false;
  if (target.kind === "session") {
    return (subject.kind === "session" || subject.kind === "artifact")
      && subject.sessionId === target.sessionId;
  }
  if (subject.kind === "artifact") {
    return subject.sessionId === target.sessionId && subject.artifactId === target.artifactId;
  }
  return false;
}

function reduceReviewOpened(
  state: ShellNavigationState,
  event: Extract<ShellNavigationEvent, { type: "review-opened" }>,
): ShellNavigationState {
  if (
    !event.sessionId
    || !event.artifactId
    || event.sessionId !== state.activeSessionId
    || (state.centralSurface.kind !== "terminal" && state.centralSurface.sessionId !== event.sessionId)
  ) {
    return state;
  }
  const refreshing = state.centralSurface.kind === "review";
  const focusTarget: FocusTarget = {
    kind: "review",
    sessionId: event.sessionId,
    artifactId: event.artifactId,
  };
  return {
    ...state,
    centralSurface: { kind: "review", sessionId: event.sessionId, artifactId: event.artifactId },
    inspector: refreshing ? state.inspector : null,
    inspectedSubject: refreshing ? state.inspectedSubject : null,
    focusTarget: refreshing ? state.focusTarget : focusTarget,
    returnTarget: state.returnTarget ?? {
      surface: "terminal",
      sessionId: event.sessionId,
      focusTarget: { kind: "terminal", sessionId: event.sessionId },
    },
    inspectorReturnFocus: refreshing ? state.inspectorReturnFocus : null,
    visibleFallbackReason: null,
  };
}

function reduceTargetMissing(
  state: ShellNavigationState,
  event: Extract<ShellNavigationEvent, { type: "target-missing" }>,
): ShellNavigationState {
  const reviewMatches = state.centralSurface.kind === "review"
    && state.centralSurface.sessionId === event.target.sessionId
    && (event.target.kind === "session" || state.centralSurface.artifactId === event.target.artifactId);
  const inspectedMatches = subjectMatchesTarget(state.inspectedSubject, event.target);
  const activeTerminalMatches = event.target.kind === "session"
    && state.centralSurface.kind === "terminal"
    && state.centralSurface.sessionId === event.target.sessionId;
  const activeSelectionMatches = event.target.kind === "session" && state.activeSessionId === event.target.sessionId;
  const returnMatches = event.target.kind === "session" && state.returnTarget?.sessionId === event.target.sessionId;
  if (!reviewMatches && !inspectedMatches && !activeTerminalMatches && !activeSelectionMatches && !returnMatches) {
    return state;
  }

  const activeSessionId = activeSelectionMatches ? null : state.activeSessionId;
  const mustLeaveCentral = reviewMatches || activeTerminalMatches;
  let focusTarget = state.focusTarget;
  let inspectorReturnFocus = state.inspectorReturnFocus;
  if (mustLeaveCentral) {
    focusTarget = terminalFocus(activeSessionId);
    inspectorReturnFocus = terminalFocus(activeSessionId);
  } else if (inspectedMatches) {
    focusTarget = state.inspectorReturnFocus ?? terminalFocus(activeSessionId);
    inspectorReturnFocus = null;
  }

  return {
    ...state,
    activeSessionId,
    centralSurface: mustLeaveCentral
      ? { kind: "terminal", sessionId: activeSessionId }
      : state.centralSurface,
    inspector: inspectedMatches ? null : state.inspector,
    inspectedSubject: inspectedMatches ? null : state.inspectedSubject,
    focusTarget,
    returnTarget: returnMatches || mustLeaveCentral ? null : state.returnTarget,
    inspectorReturnFocus,
    visibleFallbackReason: event.reason,
  };
}

function reducePreferencesRestored(
  state: ShellNavigationState,
  event: Extract<ShellNavigationEvent, { type: "preferences-restored" }>,
): ShellNavigationState {
  if (event.surface === "terminal") {
    return resetToTerminalState(state, state.activeSessionId);
  }
  if (!state.activeSessionId || !event.artifactId) {
    return resetToTerminalState(state, state.activeSessionId, {
      visibleFallbackReason: "Review could not be restored because there is no current readable artifact for the selected session.",
    });
  }
  const sessionId = state.activeSessionId;
  return {
    ...state,
    centralSurface: { kind: "review", sessionId, artifactId: event.artifactId },
    inspector: null,
    inspectedSubject: null,
    focusTarget: { kind: "review", sessionId, artifactId: event.artifactId },
    returnTarget: {
      surface: "terminal",
      sessionId,
      focusTarget: { kind: "terminal", sessionId },
    },
    inspectorReturnFocus: null,
    visibleFallbackReason: null,
  };
}

export function reduceShellNavigation(
  state: ShellNavigationState,
  event: ShellNavigationEvent,
): ShellNavigationState {
  if (event.type === "workspace-generation-changed") {
    if (event.generation <= state.workspaceGeneration) return state;
    return resetToTerminalState(state, null, { workspaceGeneration: event.generation });
  }

  if (!isCurrentGeneration(state, event.generation)) return state;

  switch (event.type) {
    case "session-selected":
      return resetToTerminalState(state, event.sessionId, {
        focusTarget: { kind: "terminal", sessionId: event.sessionId },
      });
    case "session-restored":
      return state.activeSessionId === event.sessionId
        ? state
        : resetToTerminalState(state, event.sessionId);
    case "review-opened":
      return reduceReviewOpened(state, event);
    case "review-closed": {
      if (state.centralSurface.kind !== "review") return state;
      const returnSessionId = state.returnTarget?.sessionId ?? state.centralSurface.sessionId;
      return resetToTerminalState(state, state.activeSessionId, {
        centralSurface: { kind: "terminal", sessionId: returnSessionId },
        focusTarget: state.returnTarget?.focusTarget ?? terminalFocus(returnSessionId),
      });
    }
    case "inspector-opened":
      return {
        ...state,
        inspector: event.destination,
        inspectedSubject: event.subject,
        focusTarget: { kind: "inspector", destination: event.destination },
        inspectorReturnFocus: state.inspectorReturnFocus ?? state.focusTarget,
      };
    case "inspector-closed":
      if (state.inspector === null) return state;
      return {
        ...state,
        inspector: null,
        inspectedSubject: null,
        focusTarget: state.inspectorReturnFocus ?? centralSurfaceFocus(state.centralSurface),
        inspectorReturnFocus: null,
      };
    case "target-missing":
      return reduceTargetMissing(state, event);
    case "preferences-restored":
      return reducePreferencesRestored(state, event);
  }
}

export interface ReviewDocument {
  sessionId: string;
  generation: number;
  artifactId: string;
  content: string;
  kind?: PlanDocumentKind;
  scopeKey?: string;
  selectionId?: string;
  branch?: string | null;
}

export interface ReviewState {
  document: ReviewDocument | null;
  loading: boolean;
  error: boolean;
  changed: boolean;
}

export interface PreviewTarget {
  sessionId: string;
  generation: number;
  kind: PlanDocumentKind;
  selectionId: string;
  branch?: string | null;
  ownerBranch?: string | null;
  title: string;
}

export interface PreviewDocument extends PreviewTarget {
  artifactId: string;
  content: string;
}

export interface PreviewState {
  target: PreviewTarget | null;
  document: PreviewDocument | null;
  loading: boolean;
  error: "unavailable" | "unexpected" | null;
  disconnected: boolean;
  activation: number;
}

function sessionOwnerBranch(session: SessionInfo | undefined): string | null {
  return session?.planDocuments?.branch ?? session?.branch ?? null;
}

export function resolveVisiblePreview(
  preview: PreviewState,
  session: SessionInfo | undefined,
  generation: number,
  backendConnected: boolean,
): PreviewState {
  const target = preview.target;
  if (!target || !session || target.sessionId !== session.id || target.generation !== generation
    || (target.ownerBranch ?? null) !== sessionOwnerBranch(session)) {
    return { target: null, document: null, loading: false, error: null, disconnected: false, activation: preview.activation };
  }
  if (!backendConnected) {
    return { ...preview, document: null, loading: false, error: null, disconnected: true };
  }
  return preview;
}

export interface ShellNavigationSnapshot {
  navigation: ShellNavigationState;
  review: ReviewState;
  preview: PreviewState;
  navigationDiagnostic: ShellMemoryDiagnostic | null;
  navigationRebuilding: boolean;
  visibleSubjectId: string | null;
}

export interface ShellNavigationRuntime {
  backendConnected: boolean;
  admissionEnabled: boolean;
  workspace: WorkspaceInfo | null;
  sessions: readonly SessionInfo[];
}

export interface ShellNavigationPort {
  getPlanContent: (sessionId: string, kind?: PlanDocumentKind, selectionId?: string) => Promise<string>;
  selectTerminalPlan: (
    sessionId: string,
    printedPath: string,
  ) => Promise<{ kind: PlanDocumentKind; selectionId: string; branch?: string | null } | undefined>;
  requestPlanReview: (sessionId: string, kind?: PlanDocumentKind, selectionId?: string) => Promise<void>;
  getWorkspaceNavigation: () => Promise<WorkspaceNavigationView>;
  completeWorkspaceNavigation: (surface: LastCentralSurface) => Promise<ShellMemoryResult>;
  rebuildWorkspaceNavigation: () => Promise<ShellMemoryRebuildResult>;
  digest?: (input: string) => Promise<string>;
}

export interface ShellNavigationControllerOptions {
  port?: Partial<ShellNavigationPort>;
  initialWorkspaceGeneration?: number;
  initialActiveSessionId?: string | null;
  onPlanObserved?: (sessionId: string) => void;
}

export interface ShellNavigationController {
  getSnapshot(): ShellNavigationSnapshot;
  subscribe(listener: () => void): () => void;
  beginNavigationIntent(): number;
  isNavigationIntentCurrent(intent: number, generation: number): boolean;
  registerCommandHandler(handler: ShellCommandHandler): () => void;
  dispatchCommand(command: ShellCommand, reveal?: boolean): void;
  handleLifecycleTransition(
    generation: number,
    state: BackendLifecycleEvent["state"],
    workspace?: WorkspaceInfo | null,
  ): void;
  fenceRuntime(patch: Partial<ShellNavigationRuntime>): void;
  syncRuntime(runtime: ShellNavigationRuntime): void;
  handleOwnerActiveSession(sessionId: string | null, cause?: { deliberate?: boolean }): void;
  selectSession(sessionId: string): void;
  inspect(destination: InspectorDestination | null): void;
  openReview(kind?: PlanDocumentKind): Promise<void>;
  selectTerminalPlan(sessionId: string, printedPath: string): Promise<void>;
  openDocumentPreview(kind: PlanDocumentKind): Promise<void>;
  refreshDocumentPreview(): Promise<void>;
  openPreviewInReview(): Promise<void>;
  clearDocumentPreview(): void;
  refreshReview(): Promise<void>;
  closeReview(): void;
  requestIndependentReview(sessionId: string, kind?: PlanDocumentKind, selectionId?: string): Promise<void>;
  saveNavigation(surface: LastCentralSurface): Promise<void>;
  rebuildNavigation(): Promise<void>;
  dispose(): void;
}

const defaultPort: ShellNavigationPort = {
  getPlanContent: (sessionId, kind, selectionId) =>
    kind === undefined
      ? window.orkworks.getPlanContent(sessionId)
      : window.orkworks.getPlanContent(sessionId, kind, selectionId),
  selectTerminalPlan: (sessionId, printedPath) => window.orkworks.selectTerminalPlan(sessionId, printedPath),
  requestPlanReview: (sessionId, kind, selectionId) =>
    kind === undefined
      ? window.orkworks.requestPlanReview(sessionId)
      : window.orkworks.requestPlanReview(sessionId, kind, selectionId),
  getWorkspaceNavigation: () => window.orkworks.getWorkspaceNavigation(),
  completeWorkspaceNavigation: (surface) => window.orkworks.completeWorkspaceNavigation(surface),
  rebuildWorkspaceNavigation: () => window.orkworks.rebuildWorkspaceNavigation(),
};

async function sha256Hex(input: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(input));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function reviewLocationKey(session: SessionInfo | undefined): string {
  return JSON.stringify([
    session?.enrichmentRevision,
    session?.repoRoot ?? session?.cwd,
    session?.planDocuments?.branch ?? session?.branch,
  ]);
}

function isReviewEnrichmentPending(session: SessionInfo | undefined): boolean {
  return session?.enrichment?.state === "pending";
}

function reviewScopeKey(session: SessionInfo | undefined): string {
  return JSON.stringify([
    isReviewEnrichmentPending(session),
    session?.enrichmentRevision,
    session?.repoRoot ?? session?.cwd,
    session?.planDocuments?.branch ?? session?.branch,
    session?.planDocuments?.steps.map((step) => [step.kind, step.selectionId, step.available]),
  ]);
}

/**
 * Synchronous render-time gate ensuring stale Review bytes never paint for a
 * frame when session scope, workspace generation, or backend readiness changes.
 */
export function resolveVisibleReviewDocument(
  document: ReviewDocument | null,
  session: SessionInfo | undefined,
  generation: number,
  backendConnected: boolean,
): ReviewDocument | null {
  if (!document || !backendConnected || !session) return null;
  if (
    document.sessionId !== session.id
    || document.generation !== generation
    || document.scopeKey !== reviewScopeKey(session)
  ) {
    return null;
  }
  return document;
}

function selectPreferredStep(
  session: SessionInfo | undefined,
  preferredKind?: PlanDocumentKind,
): { kind?: PlanDocumentKind; selectionId?: string } {
  const steps = session?.planDocuments?.steps;
  const kind = preferredKind
    ?? steps?.find((step) => step.kind === "implementation" && step.available)?.kind
    ?? steps?.find((step) => step.kind === "design" && step.available)?.kind;
  return {
    kind,
    selectionId: steps?.find((step) => step.kind === kind)?.selectionId ?? undefined,
  };
}

function deriveVisibleSubjectId(navigation: ShellNavigationState): string | null {
  if (navigation.inspectedSubject && "sessionId" in navigation.inspectedSubject) {
    return navigation.inspectedSubject.sessionId;
  }
  return navigation.centralSurface.sessionId;
}

type ScopeTuple = {
  sessionId: string | null;
  generation: number;
  enabled: boolean;
  scopeKey: string;
  locationKey: string;
};

function compareScopeTuples(previous: ScopeTuple, next: ScopeTuple) {
  const scopeChanged = previous.scopeKey !== next.scopeKey;
  const locationUnchanged = previous.locationKey === next.locationKey;
  const coreMatches =
    previous.sessionId === next.sessionId
    && previous.generation === next.generation
    && previous.enabled === next.enabled;
  return {
    scopeChanged,
    locationUnchanged,
    tupleChanged: !coreMatches || scopeChanged,
    sameLocation: coreMatches && locationUnchanged,
  };
}

function classifyPreviewError(error: unknown): "unavailable" | "unexpected" {
  const isUnavailable = error instanceof Error
    && /may have moved or is no longer available|Missing plan/i.test(error.message);
  return isUnavailable ? "unavailable" : "unexpected";
}

function resolveLifecycleWorkspace(
  state: BackendLifecycleEvent["state"],
  nextWorkspace: WorkspaceInfo | null | undefined,
  currentWorkspace: WorkspaceInfo | null,
): WorkspaceInfo | null {
  if (state === "ready") {
    return nextWorkspace === undefined ? currentWorkspace : nextWorkspace;
  }
  if (state === "picker" || state === "closing" || state === "unresolved") {
    return null;
  }
  return currentWorkspace;
}

/**
 * Single renderer-side owner of shell navigation, workspace-generation / intent
 * fencing, Review document loading and invalidation, persisted navigation
 * hydration, and direct shell command dispatch.
 */
export function createShellNavigationController(
  options: ShellNavigationControllerOptions = {},
): ShellNavigationController {
  const port: ShellNavigationPort = { ...defaultPort, ...options.port };
  const digestFn = port.digest ?? sha256Hex;

  let disposed = false;
  let navigation = createShellNavigationState({
    workspaceGeneration: options.initialWorkspaceGeneration ?? 0,
    activeSessionId: options.initialActiveSessionId ?? null,
  });

  // Single unified intent / generation / hydration fence.
  let navigationIntent = 0;
  let restorationIntent = 0;
  let restorationInProgress = false;
  let reviewLoadIntent = 0;
  let navigationRebuildPending = false;
  let navigationReadSequence = 0;
  let restoredNavigationGeneration: number | null = null;
  let lastHydrationKey: string | null = null;
  let restoringReview: { generation: number; scopeKey: string; intent: number } | null = null;

  // Navigation persistence diagnostic state.
  let navigationDiagnostic: ShellMemoryDiagnostic | null = null;
  let navigationRebuilding = false;

  // Review document state (previously split across useSessionReview.ts and App.tsx).
  let reviewDocument: ReviewDocument | null = null;
  let reviewLoading = false;
  let reviewError = false;
  let reviewChanged = false;
  let previousDigest: string | null = null;
  let reviewRequest = 0;
  let selectedKind: PlanDocumentKind | undefined;
  let selectedId: string | undefined;
  let selectedBranch: string | null | undefined;
  let explicitSelection: number | null = null;
  let lastReviewKind: PlanDocumentKind | undefined;
  let lastReviewDocument: ReviewDocument | null = null;
  const reviewRequests = new Map<string, Promise<void>>();

  let previewTarget: PreviewTarget | null = null;
  let previewDocument: PreviewDocument | null = null;
  let previewLoading = false;
  let previewError: PreviewState["error"] = null;
  let previewRequest = 0;
  let previewActivation = 0;
  let previewSelectionRequest = 0;
  let previewSelectionQueue: Promise<void> = Promise.resolve();
  let previewNeedsRevalidation = false;

  // Runtime snapshot synced from React / caller.
  let runtime: ShellNavigationRuntime = {
    backendConnected: false,
    admissionEnabled: false,
    workspace: null,
    sessions: [],
  };

  function captureScopeTuple(): ScopeTuple {
    const session = activeSession();
    return {
      sessionId: navigation.activeSessionId,
      generation: navigation.workspaceGeneration,
      enabled: runtime.backendConnected && !!session,
      scopeKey: reviewScopeKey(session),
      locationKey: reviewLocationKey(session),
    };
  }

  let fencedScope: ScopeTuple = captureScopeTuple();
  let syncedScope: ScopeTuple = { ...fencedScope };

  // Presenter command handler (direct dispatch, no ShellCommandRequest prop ping-pong).
  let commandHandler: ShellCommandHandler | null = null;
  let pendingCommand: { command: ShellCommand; reveal: boolean } | null = null;

  const listeners = new Set<() => void>();
  let snapshot = buildSnapshot();

  function activeSession(): SessionInfo | undefined {
    return runtime.sessions.find((session) => session.id === navigation.activeSessionId);
  }

  function currentWorkspaceKey(): string | null {
    return runtime.workspace?.workspaceIdentity || runtime.workspace?.path || null;
  }

  function isReviewEnabled(): boolean {
    return runtime.backendConnected && !!activeSession();
  }

  function visibleReviewDocument(): ReviewDocument | null {
    return resolveVisibleReviewDocument(
      reviewDocument,
      activeSession(),
      navigation.workspaceGeneration,
      runtime.backendConnected,
    );
  }

  function buildSnapshot(): ShellNavigationSnapshot {
    const currentPreview = previewTarget?.sessionId === navigation.activeSessionId
      && previewTarget.generation === navigation.workspaceGeneration
      ? previewTarget : null;
    return {
      navigation,
      review: {
        document: visibleReviewDocument(),
        loading: reviewLoading,
        error: reviewError,
        changed: reviewChanged,
      },
      preview: {
        target: currentPreview,
        document: currentPreview && runtime.backendConnected ? previewDocument : null,
        loading: currentPreview ? previewLoading || (previewNeedsRevalidation && runtime.backendConnected) : false,
        error: currentPreview ? previewError : null,
        disconnected: !!currentPreview && !runtime.backendConnected,
        activation: previewActivation,
      },
      navigationDiagnostic,
      navigationRebuilding,
      visibleSubjectId: deriveVisibleSubjectId(navigation),
    };
  }

  function emit(): void {
    if (disposed) return;
    snapshot = buildSnapshot();
    for (const listener of listeners) listener();
  }

  function dispatch(event: ShellNavigationEvent): boolean {
    const next = reduceShellNavigation(navigation, event);
    if (next === navigation) return false;
    navigation = next;
    return true;
  }

  function resetReviewState(): boolean {
    const changed = reviewDocument !== null || reviewLoading || reviewError || reviewChanged;
    ++reviewRequest;
    reviewDocument = null;
    selectedKind = undefined;
    selectedId = undefined;
    selectedBranch = undefined;
    previousDigest = null;
    reviewChanged = false;
    reviewLoading = false;
    reviewError = false;
    explicitSelection = null;
    return changed;
  }

  function resetPreviewState(): boolean {
    const changed = previewTarget !== null || previewDocument !== null || previewLoading || previewError !== null;
    ++previewRequest;
    ++previewSelectionRequest;
    previewTarget = null;
    previewDocument = null;
    previewLoading = false;
    previewError = null;
    previewNeedsRevalidation = false;
    return changed;
  }

  function invalidatePreviewForDisconnect(): boolean {
    if (!previewTarget || previewNeedsRevalidation) return false;
    ++previewRequest;
    previewDocument = null;
    previewLoading = false;
    previewError = null;
    previewNeedsRevalidation = true;
    return true;
  }

  function previewTitle(kind: PlanDocumentKind, selectionId: string): string {
    const step = activeSession()?.planDocuments?.steps.find(
      (item) => item.kind === kind && item.selectionId === selectionId,
    );
    return step?.title?.trim() || (kind === "design" ? "Design / specification" : "Implementation plan");
  }

  function isPreviewContextCurrent(target: PreviewTarget): boolean {
    return !disposed
      && runtime.backendConnected
      && navigation.activeSessionId === target.sessionId
      && navigation.workspaceGeneration === target.generation;
  }

  function isPreviewRequestActive(token: number, activate: boolean): boolean {
    return !disposed
      && previewRequest === token
      && (!activate || navigation.inspector === "document");
  }

  function beginPreviewActivation(target: PreviewTarget): void {
    ++navigationIntent;
    ++previewActivation;
    resetReviewState();
    if (navigation.centralSurface.kind === "review") {
      dispatch({ type: "review-closed", generation: target.generation });
      void saveNavigation("terminal");
    }
    const subject = resolveInspectorSubject("document", target.sessionId, currentWorkspaceKey());
    if (subject) {
      dispatch({ type: "inspector-opened", destination: "document", subject, generation: target.generation });
    }
  }

  async function loadPreview(target: PreviewTarget, activate = true): Promise<void> {
    if (!isPreviewContextCurrent(target)) return;
    const token = ++previewRequest;
    previewNeedsRevalidation = false;
    previewTarget = target;
    previewDocument = null;
    previewLoading = true;
    previewError = null;
    if (activate) beginPreviewActivation(target);
    emit();
    try {
      const content = await port.getPlanContent(target.sessionId, target.kind, target.selectionId);
      const artifactId = await digestFn(`${target.kind}\0${content}`);
      if (!isPreviewRequestActive(token, activate) || !isPreviewContextCurrent(target)) return;
      previewDocument = { ...target, content, artifactId };
      previewError = null;
      options.onPlanObserved?.(target.sessionId);
    } catch (error) {
      if (!isPreviewRequestActive(token, activate)) return;
      previewDocument = null;
      previewError = classifyPreviewError(error);
    } finally {
      if (!disposed && previewRequest === token) {
        previewLoading = false;
        emit();
      }
    }
  }

  function markReviewUnavailable(kind?: PlanDocumentKind, selectionId?: string): void {
    resetReviewState();
    selectedKind = kind;
    selectedId = selectionId;
    reviewError = true;
  }

  function acceptReviewResult(generation: number, persist: boolean): boolean {
    return navigation.workspaceGeneration === generation
      && (!(persist || navigation.centralSurface.kind !== "review")
        || navigationIntent === reviewLoadIntent);
  }

  function applySynchronousScopeFence(): void {
    const next = captureScopeTuple();
    const { tupleChanged, sameLocation } = compareScopeTuples(fencedScope, next);
    if (tupleChanged) {
      fencedScope = next;
      if (explicitSelection === null || !sameLocation) {
        ++reviewRequest;
      }
    } else {
      fencedScope.locationKey = next.locationKey;
    }
    if (!runtime.backendConnected) {
      lastHydrationKey = null;
    }
  }

  async function saveNavigation(surface: LastCentralSurface): Promise<void> {
    if (!runtime.admissionEnabled || disposed) return;
    const generation = navigation.workspaceGeneration;
    try {
      const result = await port.completeWorkspaceNavigation(surface);
      if (disposed || navigation.workspaceGeneration !== generation) return;
      const diagnostic = result.ok ? null : result.diagnostic;
      if (navigationDiagnostic === diagnostic) return;
      navigationDiagnostic = diagnostic;
      emit();
    } catch {
      if (disposed || navigation.workspaceGeneration !== generation) return;
      if (navigationDiagnostic === "write_failed") return;
      navigationDiagnostic = "write_failed";
      emit();
    }
  }

  function resolveReviewSelection(
    printedPath: string | undefined,
    kind: PlanDocumentKind | undefined,
    selectionId: string | undefined,
    branch: string | null | undefined,
  ): {
    kind: PlanDocumentKind | undefined;
    selectionId: string | undefined;
    branch: string | null | undefined;
  } {
    if (printedPath !== undefined) {
      return { kind: undefined, selectionId: undefined, branch: undefined };
    }
    const requestedKind = kind ?? selectedKind;
    const keepExistingId = kind === undefined || kind === selectedKind;
    const requestedId = selectionId ?? (keepExistingId ? selectedId : undefined);
    let requestedBranch: string | null | undefined;
    if (branch !== undefined) {
      requestedBranch = branch;
    } else if (kind === undefined) {
      requestedBranch = selectedBranch;
    }
    return { kind: requestedKind, selectionId: requestedId, branch: requestedBranch };
  }

  function applyLoadedReviewDocument(next: ReviewDocument, persist: boolean): void {
    lastReviewKind = next.kind;
    lastReviewDocument = next;
    // A clicked artifact may be selected before polling reports availability.
    // The successful validated read is current evidence for this exact session.
    options.onPlanObserved?.(next.sessionId);
    dispatch({
      type: "review-opened",
      sessionId: next.sessionId,
      artifactId: next.artifactId,
      generation: next.generation,
    });
    if (persist) void saveNavigation("review");
    reviewChanged = previousDigest !== null && previousDigest !== next.artifactId;
    previousDigest = next.artifactId;
    reviewDocument = next;
    reviewError = false;
    emit();
  }

  function handleReviewLoadFailure(
    error: unknown,
    generation: number,
    token: number,
    persist: boolean,
    restoring: boolean,
    printedPath: string | undefined,
  ): void {
    if (disposed || reviewRequest !== token) return;
    // A rejected click stays in Terminal and reports the sidecar's explanation.
    if (printedPath !== undefined) throw error;
    if (!acceptReviewResult(generation, persist)) return;
    if (restoring) {
      dispatch({ type: "preferences-restored", surface: "review", artifactId: null, generation });
    } else {
      reviewError = true;
    }
    emit();
  }

  async function loadReview(
    persist = true,
    restoring = false,
    printedPath?: string,
    kind?: PlanDocumentKind,
    selectionId?: string,
    branch?: string | null,
  ): Promise<void> {
    const sessionId = navigation.activeSessionId;
    const generation = navigation.workspaceGeneration;
    if (!sessionId || !isReviewEnabled() || disposed) return;

    const token = ++reviewRequest;
    let selection = resolveReviewSelection(printedPath, kind, selectionId, branch);
    if (printedPath !== undefined) explicitSelection = token;
    selectedKind = selection.kind;
    selectedId = selection.selectionId;
    selectedBranch = selection.branch;
    reviewLoading = true;
    // Never retain old document bytes across a refresh that may fail validation.
    reviewDocument = null;
    emit();

    try {
      if (printedPath !== undefined) {
        const picked = await port.selectTerminalPlan(sessionId, printedPath);
        if (disposed || reviewRequest !== token) return;
        selection = { kind: picked?.kind, selectionId: picked?.selectionId, branch: picked?.branch };
        selectedKind = selection.kind;
        selectedId = selection.selectionId;
        selectedBranch = selection.branch;
      }
      const content = selection.kind === undefined
        ? await port.getPlanContent(sessionId)
        : await port.getPlanContent(sessionId, selection.kind, selection.selectionId);
      const artifactId = await digestFn(`${selection.kind ?? "legacy"}\0${content}`);
      if (disposed || reviewRequest !== token) return;
      const next: ReviewDocument = {
        sessionId,
        generation,
        artifactId,
        content,
        kind: selection.kind,
        scopeKey: reviewScopeKey(activeSession()),
        selectionId: selection.selectionId,
        branch: selection.branch,
      };
      if (!acceptReviewResult(next.generation, persist)) return;
      applyLoadedReviewDocument(next, persist);
    } catch (error) {
      handleReviewLoadFailure(error, generation, token, persist, restoring, printedPath);
    } finally {
      if (explicitSelection === token) explicitSelection = null;
      if (!disposed && reviewRequest === token) {
        reviewLoading = false;
        emit();
      }
    }
  }

  function hydrateWorkspaceNavigation(): void {
    const generation = navigation.workspaceGeneration;
    const session = activeSession();
    const enrichmentPending = isReviewEnrichmentPending(session);
    const currentScopeKey = reviewScopeKey(session);
    if (restoringReview?.generation === generation && restoringReview.scopeKey !== currentScopeKey) {
      // The old document request loses its scope. Retry only the original navigation.
      const interrupted = restoringReview;
      restoringReview = null;
      if (interrupted.intent === navigationIntent) {
        restoredNavigationGeneration = null;
        lastHydrationKey = null;
      }
    }
    if (!runtime.backendConnected || !runtime.workspace || enrichmentPending || restoredNavigationGeneration === generation) return;
    const hydrationKey = `${generation}:${runtime.workspace.workspaceIdentity || runtime.workspace.path}:${session?.id ?? ""}`;
    if (lastHydrationKey === hydrationKey) return;
    lastHydrationKey = hydrationKey;

    // Diagnostics belong to the ready workspace even before a session is restored.
    if (session) restoredNavigationGeneration = generation;
    const intent = navigationIntent;
    const sessionId = session?.id ?? null;
    const readSequence = ++navigationReadSequence;

    void port.getWorkspaceNavigation().then((saved) => {
      if (disposed || navigation.workspaceGeneration !== generation || navigationReadSequence !== readSequence) return;
      navigationDiagnostic = saved.diagnostic;
      emit();
      if (
        saved.diagnostic
        || !session
        || intent !== restorationIntent
        || navigationIntent !== intent
        || navigation.activeSessionId !== sessionId
      ) {
        return;
      }
      if (saved.lastCentralSurface === "review") {
        const current = activeSession();
        const scope = reviewScopeKey(current);
        if (current?.id !== sessionId) return;
        if (isReviewEnrichmentPending(current)) {
          restoredNavigationGeneration = null;
          lastHydrationKey = null;
          return;
        }
        if (current.hasOpenablePlan) {
          const preferred = selectPreferredStep(current);
          reviewLoadIntent = intent;
          const attempt = { generation, scopeKey: scope, intent };
          restoringReview = attempt;
          void loadReview(false, true, undefined, preferred.kind, preferred.selectionId)
            .finally(() => {
              if (restoringReview === attempt && reviewScopeKey(activeSession()) === scope) {
                restoringReview = null;
              }
            });
        } else {
          dispatch({ type: "preferences-restored", surface: "review", artifactId: null, generation });
          emit();
        }
      }
    }).catch(() => {
      if (!disposed && navigation.workspaceGeneration === generation && navigationReadSequence === readSequence) {
        navigationDiagnostic = "restore_failed";
        emit();
      }
    });
  }

  function syncPreviewWithRuntime(): void {
    if (!previewTarget) return;
    const targetMismatched = navigation.activeSessionId !== previewTarget.sessionId
      || navigation.workspaceGeneration !== previewTarget.generation
      || (previewTarget.ownerBranch ?? null) !== sessionOwnerBranch(activeSession());
    if (targetMismatched) {
      resetPreviewState();
      if (navigation.inspector === "document") {
        const subject = resolveInspectorSubject("details", navigation.activeSessionId, currentWorkspaceKey());
        if (subject) dispatch({ type: "inspector-opened", destination: "details", subject, generation: navigation.workspaceGeneration });
        else dispatch({ type: "inspector-closed", generation: navigation.workspaceGeneration });
      }
      emit();
      return;
    }
    if (!runtime.backendConnected && invalidatePreviewForDisconnect()) {
      emit();
    } else if (previewNeedsRevalidation && runtime.backendConnected && runtime.admissionEnabled) {
      void loadPreview(previewTarget, false);
    }
  }

  function syncScopeTupleWithRuntime(): {
    scopeChanged: boolean;
    locationUnchanged: boolean;
    stateMutated: boolean;
  } {
    const next = captureScopeTuple();
    const { scopeChanged, locationUnchanged, tupleChanged, sameLocation } = compareScopeTuples(syncedScope, next);
    let stateMutated = false;
    if (tupleChanged) {
      syncedScope = next;
      fencedScope = { ...next };
      if ((explicitSelection === null || !sameLocation) && resetReviewState()) {
        stateMutated = true;
      }
    } else {
      syncedScope.locationKey = next.locationKey;
      fencedScope.locationKey = next.locationKey;
    }
    return { scopeChanged, locationUnchanged, stateMutated };
  }

  function reloadReviewForScopeChange(
    session: SessionInfo | undefined,
    sessionId: string | null,
    generation: number,
    locationUnchanged: boolean,
  ): boolean {
    const previous = lastReviewDocument;
    if (
      locationUnchanged
      && previous?.sessionId === sessionId
      && previous.generation === generation
      && previous.branch !== undefined
      && previous.branch !== session?.planDocuments?.branch
    ) {
      reviewLoadIntent = ++navigationIntent;
      void loadReview(false, false, undefined, previous.kind, previous.selectionId, previous.branch);
      return false;
    }
    const steps = session?.planDocuments?.steps;
    const priorStep = steps?.find((step) => step.kind === lastReviewKind);
    if (!session?.hasOpenablePlan || (priorStep && !priorStep.available)) {
      markReviewUnavailable(priorStep?.kind ?? lastReviewKind, priorStep?.selectionId ?? undefined);
      return true;
    }
    const availableLastKind = steps?.find((step) => step.kind === lastReviewKind && step.available)?.kind;
    const preferred = selectPreferredStep(session, availableLastKind);
    reviewLoadIntent = ++navigationIntent;
    void loadReview(false, false, undefined, preferred.kind, preferred.selectionId);
    return false;
  }

  function beginNavigationIntent(): number {
    const intent = ++navigationIntent;
    if (reviewLoading && !reviewError && navigation.centralSurface.kind === "terminal") {
      if (resetReviewState()) emit();
    }
    return intent;
  }

  return {
    getSnapshot() {
      return snapshot;
    },

    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },

    beginNavigationIntent,

    isNavigationIntentCurrent(intent, generation) {
      return navigationIntent === intent && navigation.workspaceGeneration === generation;
    },

    registerCommandHandler(handler) {
      commandHandler = handler;
      if (pendingCommand) {
        const queued = pendingCommand;
        pendingCommand = null;
        handler(queued.command, queued.reveal);
      }
      return () => {
        if (commandHandler === handler) commandHandler = null;
      };
    },

    dispatchCommand(command, reveal = false) {
      if (disposed) return;
      beginNavigationIntent();
      if (commandHandler) commandHandler(command, reveal);
      else pendingCommand = { command, reveal };
    },

    handleLifecycleTransition(generation, state, nextWorkspace) {
      // Preserve the transition-start intent through opening/starting/retrying.
      // Readiness must not make intervening user navigation look like hydration.
      if (!restorationInProgress) restorationIntent = navigationIntent;
      restorationInProgress = ["opening", "closing", "starting", "retrying"].includes(state);
      const isReady = state === "ready";
      runtime = {
        backendConnected: isReady,
        admissionEnabled: isReady,
        workspace: resolveLifecycleWorkspace(state, nextWorkspace, runtime.workspace),
        sessions: [],
      };
      navigationDiagnostic = null;
      navigationRebuilding = false;
      lastHydrationKey = null;
      restoringReview = null;
      resetReviewState();
      resetPreviewState();
      dispatch({ type: "workspace-generation-changed", generation });
      fencedScope = captureScopeTuple();
      syncedScope = { ...fencedScope };
      emit();
    },

    fenceRuntime(patch) {
      if (disposed) return;
      runtime = { ...runtime, ...patch };
      if (patch.backendConnected === false && invalidatePreviewForDisconnect()) emit();
      applySynchronousScopeFence();
    },

    syncRuntime(nextRuntime) {
      if (disposed) return;
      runtime = nextRuntime;
      syncPreviewWithRuntime();
      if (!runtime.backendConnected) {
        lastHydrationKey = null;
      }

      const session = activeSession();
      const sessionId = navigation.activeSessionId;
      const generation = navigation.workspaceGeneration;
      const { scopeChanged, locationUnchanged, stateMutated: scopeResetMutated } = syncScopeTupleWithRuntime();
      let stateMutated = scopeResetMutated;

      const enrichmentPending = isReviewEnrichmentPending(session);
      if (scopeChanged && !enrichmentPending && navigation.centralSurface.kind === "review") {
        if (reloadReviewForScopeChange(session, sessionId, generation, locationUnchanged)) {
          stateMutated = true;
        }
      }

      if (navigation.centralSurface.kind === "review" && !enrichmentPending && !session?.hasOpenablePlan) {
        const dismissed = dispatch({
          type: "target-missing",
          target: {
            kind: "artifact",
            sessionId: navigation.centralSurface.sessionId,
            artifactId: navigation.centralSurface.artifactId,
          },
          reason: "The reviewed plan is no longer available.",
          generation,
        });
        if (dismissed) stateMutated = true;
      }

      if (stateMutated || snapshot.review.document !== visibleReviewDocument()) {
        emit();
      }
      hydrateWorkspaceNavigation();
    },

    handleOwnerActiveSession(sessionId, { deliberate } = {}) {
      if (disposed) return;
      const generation = navigation.workspaceGeneration;
      let changed = false;
      if (sessionId === null && navigation.activeSessionId !== null) {
        changed = dispatch({
          type: "target-missing",
          target: { kind: "session", sessionId: navigation.activeSessionId },
          reason: deliberate ? null : "The selected session is no longer available.",
          generation,
        });
      } else {
        changed = dispatch({ type: "session-restored", sessionId, generation });
      }
      if (changed) {
        resetReviewState();
        resetPreviewState();
        fencedScope = captureScopeTuple();
        syncedScope = { ...fencedScope };
        emit();
      }
    },

    selectSession(sessionId) {
      if (disposed) return;
      ++navigationIntent;
      restoringReview = null;
      resetReviewState();
      resetPreviewState();
      dispatch({
        type: "session-selected",
        sessionId,
        generation: navigation.workspaceGeneration,
      });
      fencedScope = captureScopeTuple();
      syncedScope = { ...fencedScope };
      emit();
      void saveNavigation("terminal");
    },

    inspect(destination) {
      if (disposed) return;
      if (destination === "document" && !previewTarget) return;
      ++navigationIntent;
      if (destination) {
        const subject = resolveInspectorSubject(destination, navigation.activeSessionId, currentWorkspaceKey());
        if (!subject) return;
        if (dispatch({
          type: "inspector-opened",
          destination,
          subject,
          generation: navigation.workspaceGeneration,
        })) {
          emit();
        }
      } else if (dispatch({
        type: "inspector-closed",
        generation: navigation.workspaceGeneration,
      })) {
        emit();
      }
    },

    openReview(kind) {
      reviewLoadIntent = ++navigationIntent;
      const preferred = selectPreferredStep(activeSession(), kind);
      return loadReview(true, false, undefined, preferred.kind, preferred.selectionId);
    },

    selectTerminalPlan(sessionId, printedPath) {
      if (disposed || !runtime.admissionEnabled || sessionId !== navigation.activeSessionId) {
        return Promise.reject(new Error("Select the session again before opening its document."));
      }
      const generation = navigation.workspaceGeneration;
      const intent = navigationIntent;
      const ownerBranch = sessionOwnerBranch(activeSession());
      const token = ++previewSelectionRequest;
      const selection = previewSelectionQueue.then(async () => {
        if (disposed || navigationIntent !== intent || previewSelectionRequest !== token || navigation.workspaceGeneration !== generation
          || navigation.activeSessionId !== sessionId || !runtime.admissionEnabled
          || sessionOwnerBranch(activeSession()) !== ownerBranch) {
          return { current: false } as const;
        }
        return { current: true, value: await port.selectTerminalPlan(sessionId, printedPath) } as const;
      });
      previewSelectionQueue = selection.then(() => {}, () => {});
      return selection.then(async result => {
        if (!result.current || disposed || navigationIntent !== intent || previewSelectionRequest !== token || navigation.workspaceGeneration !== generation
          || navigation.activeSessionId !== sessionId || !runtime.admissionEnabled
          || sessionOwnerBranch(activeSession()) !== ownerBranch) return;
        const selected = result.value;
        if (!selected) {
          resetPreviewState();
          resetReviewState();
          reviewLoadIntent = ++navigationIntent;
          await loadReview(true, false);
          return;
        }
        const target: PreviewTarget = {
          sessionId, generation, kind: selected.kind, selectionId: selected.selectionId,
          branch: selected.branch,
          ownerBranch,
          title: previewTitle(selected.kind, selected.selectionId),
        };
        if (previewTarget?.sessionId === target.sessionId && previewTarget.kind === target.kind
          && previewTarget.selectionId === target.selectionId && previewDocument && !previewError
          && !reviewLoading && !reviewError && navigation.centralSurface.kind !== "review") {
          const subject = resolveInspectorSubject("document", sessionId, currentWorkspaceKey());
          ++navigationIntent;
          ++previewActivation;
          if (subject) dispatch({ type: "inspector-opened", destination: "document", subject, generation });
          emit();
          return;
        }
        await loadPreview(target);
      });
    },

    openDocumentPreview(kind) {
      const session = activeSession();
      const step = session?.planDocuments?.steps.find(item => item.kind === kind && item.available);
      if (disposed || !runtime.admissionEnabled || !session || !step?.selectionId) {
        return Promise.reject(new Error("The selected document is unavailable."));
      }
      ++previewSelectionRequest;
      return loadPreview({
        sessionId: session.id, generation: navigation.workspaceGeneration, kind,
        selectionId: step.selectionId, branch: session.planDocuments?.branch,
        ownerBranch: session.planDocuments?.branch ?? session.branch,
        title: step.title?.trim() || (kind === "design" ? "Design / specification" : "Implementation plan"),
      });
    },

    refreshDocumentPreview() {
      if (!previewTarget) return Promise.resolve();
      ++previewSelectionRequest;
      return loadPreview(previewTarget);
    },

    openPreviewInReview() {
      if (!previewTarget || !runtime.admissionEnabled
        || previewTarget.sessionId !== navigation.activeSessionId
        || previewTarget.generation !== navigation.workspaceGeneration) {
        return Promise.reject(new Error("The selected document is unavailable."));
      }
      const target = previewTarget;
      ++previewSelectionRequest;
      reviewLoadIntent = ++navigationIntent;
      return loadReview(true, false, undefined, target.kind, target.selectionId, target.branch);
    },

    clearDocumentPreview() {
      if (resetPreviewState()) emit();
    },

    refreshReview() {
      reviewLoadIntent = ++navigationIntent;
      return loadReview(false);
    },

    closeReview() {
      if (disposed) return;
      const wasReview = navigation.centralSurface.kind === "review";
      ++navigationIntent;
      restoringReview = null;
      resetReviewState();
      dispatch({ type: "review-closed", generation: navigation.workspaceGeneration });
      emit();
      if (wasReview) void saveNavigation("terminal");
    },

    requestIndependentReview(sessionId, kind, selectionId) {
      const target = runtime.sessions.find((session) => session.id === sessionId);
      if (disposed || !runtime.admissionEnabled || !isSessionAlive(target)) {
        return Promise.reject(new Error("Independent review requires an active session."));
      }
      const key = `${navigation.workspaceGeneration}:${sessionId}:${kind ?? "legacy"}:${selectionId ?? ""}`;
      const pending = reviewRequests.get(key);
      if (pending) return pending;
      const request = port.requestPlanReview(sessionId, kind, selectionId);
      reviewRequests.set(key, request);
      const settled = () => { reviewRequests.delete(key); };
      void request.then(settled, settled);
      return request;
    },

    saveNavigation,

    async rebuildNavigation() {
      if (navigationRebuildPending || disposed) return;
      navigationRebuildPending = true;
      ++navigationReadSequence;
      const generation = navigation.workspaceGeneration;
      navigationRebuilding = true;
      emit();
      try {
        const result = await port.rebuildWorkspaceNavigation();
        if (disposed || navigation.workspaceGeneration !== generation) return;
        if (result.ok) navigationDiagnostic = null;
        else if (result.diagnostic !== "user_cancelled") navigationDiagnostic = result.diagnostic;
        emit();
      } catch {
        if (!disposed && navigation.workspaceGeneration === generation) {
          navigationDiagnostic = "restore_failed";
          emit();
        }
      } finally {
        navigationRebuildPending = false;
        if (!disposed && navigation.workspaceGeneration === generation) {
          ++navigationReadSequence;
          navigationRebuilding = false;
          emit();
        }
      }
    },

    dispose() {
      disposed = true;
      ++reviewRequest;
      restoringReview = null;
      reviewDocument = null;
      lastReviewDocument = null;
      reviewRequests.clear();
      commandHandler = null;
      pendingCommand = null;
      listeners.clear();
    },
  };
}
