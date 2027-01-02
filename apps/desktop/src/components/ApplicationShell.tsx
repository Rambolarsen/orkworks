import ToolbarCommands from "./ToolbarCommands";
import { recoverySource } from "../ordinaryContinuation";
import { isHistoricalSession, isSessionAlive } from "../sessionRuntimeState";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { PanelLeft, PanelRight, Search, Plus, ChevronDown, ArrowLeft, ArrowRight, Folder, FileText, GitCompare, Terminal, Lightbulb, BookOpen, Settings, Pin, PinOff, X, Copy, Check, CircleAlert } from "lucide-react";
import AutoArchiveWarningBanner from "./AutoArchiveWarningBanner";
import { pushToast } from "../feedback";
import type {
  CentralSurface,
  FocusTarget,
  ShellCommand,
  ShellCommandHandler,
  InspectorDestination,
  ShellNavigationController,
  PreviewState,
} from "../shellNavigation";
import type { ManagedWorktreeRemoveResult, PlanDocumentKind, ResumeStrategy, SessionAction, SessionAttention, SessionInfo, WorkflowRecommendation, WorkspaceInfo } from "../api";
import type { HarnessConfig, HarnessConfigEntry } from "../harnessTypes";
import type { DebugSettings } from "../appSettingsTypes";
import type { ShellPreferences } from "../orkworksWindow";
import { resumeChoices } from "../labels";
import { harnessDisplayName, sessionCodingTool } from "../sessionProviderContext";
import { computeShellLayout } from "../fixedShellLayout";
import {
  clearRoundTrip,
  createRoundTripState,
  deriveRoundTripScope,
  enterChangesFromReview,
  enterReviewFromChanges,
  invalidateRoundTripForScopeChange,
  syncRoundTripScope,
  type ChangesReadingPosition,
  type ReviewReadingPosition,
  type RoundTripState,
} from "../reviewRoundTrip";
import { ReviewRoundTripContext, type ReviewRoundTripBridge } from "./ReviewPanel";
import SessionListPanel from "./SessionListPanel";
import PagedWorkspaceSessions from "./PagedWorkspaceSessions";
import SessionJumpPicker from "./SessionJumpPicker";
import { formatHotkeyLabel } from "../hotkeyLabel";
import { orderedAllLoadedSessions, rememberJumpSelection, type SessionListFilter } from "../sessionJump";
import SessionAppMenu from "./SessionAppMenu";
import ResumeChooser from "./ResumeChooser";
import GitChangesPanel from "./GitChangesPanel";
import SessionDetailPanel from "./SessionDetailPanel";
import DocumentPreview, { type PreviewReadingPosition } from "./DocumentPreview";
import TerminalPanel from "./TerminalPanel";
import AttachTerminalImageButton from "./AttachTerminalImageButton";
import { isSessionStarting } from "../terminalPresentation";
import { eligibleFixTargetSessions } from "../taskmasterFixHandoff";
import RecommendationsPanel from "./RecommendationsPanel";
import SkillsSettings from "./SkillsSettings";
import ActionsOverview from "./ActionsOverview";
import { buildActionsOverview, selectNextAttentionSessionId, type ActionRow, type ActionsSourceStatus } from "../actionsOverview";
import { useActionsRecommendations } from "../useActionsRecommendations";
import RegionSeparator from "./RegionSeparator";
import { createWarmSwitchTracker } from "../terminalWebgl";
import { disposeAllTerminals } from "../terminalStore";
import { useCompactPopover } from "../useCompactPopover";
import { useSessionAttentionAlerts } from "../useSessionAttentionAlerts";
import {
  SHELL_DESTINATION_TITLES,
  classifyLayoutEscape,
  deriveShellVisibility,
  findResumeButtonForSessionsTab,
  focusSessionsRegion,
  focusShellFallback,
  focusTerminalHeadingFallback,
  isToolbarControlCoveredByOverlay,
  resolveAutoArchiveWarning,
  resolveClosePageFocusIntent,
  resolveInvokerSelector,
  resolveKnownSessionIds,
  type KnownSessionIds,
  resolveReturnTarget,
  resolveToolbarStaticSubtitle,
  resolveToolbarSurface,
  resolveToolbarTitle,
  resolveUtilityHeading,
  resolveUtilityReturnLabel,
} from "../applicationShellHelpers";

export type { InspectorDestination, ShellCommand };

type TerminalFocusIntent = "terminal" | { resumeSessionId: string; workspaceGeneration: number };
type ShellFocusIntent = "composer" | "page" | "return" | "review-return" | "document-return" | "terminal-heading" | "sessions" | TerminalFocusIntent;
type CopyStatus = "ready" | "copying" | "copied" | "failed";

const ENABLED_RESUME_BUTTON = "button[data-shell-resume]:enabled";
const COPY_STATUS_NOTICE: Record<CopyStatus, string> = {
  ready: "",
  copying: "",
  copied: "Prompt copied. Paste it into the terminal and submit it when ready.",
  failed: "Could not copy the continuation prompt. Try again.",
};
const COPY_STATUS_ICON: Record<CopyStatus, typeof Copy> = { ready: Copy, copying: Copy, copied: Check, failed: CircleAlert };

function CopyContinuationPrompt({ onCopied }: Readonly<{ onCopied: () => void }>) {
  const [status, setStatus] = useState<CopyStatus>("ready");
  async function copyPrompt(button: HTMLButtonElement) {
    setStatus("copying");
    try {
      await navigator.clipboard.writeText("Keep going with the current task.");
    } catch {
      setStatus("failed");
      return;
    }
    // A selection or workspace change replaces the keyed button.
    if (!button.isConnected) return;
    setStatus("copied");
    onCopied();
  }
  const notice = COPY_STATUS_NOTICE[status];
  const Icon = COPY_STATUS_ICON[status];
  return <>
    <button type="button" data-copy-continuation-prompt aria-label="Copy continuation prompt"
      title={notice || "Copy continuation prompt"} disabled={status === "copying"} onClick={event => void copyPrompt(event.currentTarget)}>
      <Icon size={16} aria-hidden="true" />
      <span>Copy continuation</span>
    </button>
    <output className="sr-only">{notice}</output>
  </>;
}

export function shouldShowRecommendationsPanel(hasWorkspace: boolean): boolean {
  return hasWorkspace;
}

export interface ShellWorkspaceProps {
  info: WorkspaceInfo | null;
  control: ReactNode;
  generation: number;
  isSwitching: boolean;
  backendStatus: string;
  onOpen: () => void;
  onBackendUnavailable: () => void;
  onRetryBackend: () => void;
}

export interface ShellSessionsProps {
  items: SessionInfo[];
  sourceStatus?: ActionsSourceStatus;
  alertNavigationBlocked?: boolean;
  activeId: string | null;
  unreadIds: ReadonlySet<string>;
  acknowledgedIds: ReadonlySet<string>;
  harnesses: HarnessConfigEntry[];
  resumeTick: number;
  resumingIds?: ReadonlySet<string>;
  onSelect: (id: string) => void;
  onAction?: (id: string, action: SessionAction, token: string) => Promise<void>;
  onRemoveManagedWorktree?: (id: string, token: string) => Promise<ManagedWorktreeRemoveResult | void>;
  onResume: (id: string, strategy?: ResumeStrategy) => void;
  onRowResume?: (id: string) => void;
  onContinueInFreshSession?: (session: SessionInfo) => void;
  onApplyDebugAttention: (id: string, attention: SessionAttention, message?: string) => void;
  onTitleUpdated?: () => void;
  onFocusTerminal: () => void;
}

export interface ShellNavigationProps {
  controller?: ShellNavigationController;
  centralSurface?: CentralSurface;
  inspector: InspectorDestination | null;
  visibleSubjectId: string | null;
  focusTarget?: FocusTarget;
  onInspect: (destination: InspectorDestination | null) => void;
  onRegisterCommand?: (handler: ShellCommandHandler) => () => void;
}

export interface ShellReviewProps {
  content?: ReactNode;
  loading?: boolean;
  error?: boolean;
  onOpen?: (kind?: PlanDocumentKind) => void;
  onSelectPlan?: (sessionId: string, path: string) => Promise<void>;
  onRequestPlanReview?: (sessionId: string) => Promise<void>;
  onClose?: () => void;
}

export interface ShellDocumentPreviewProps {
  state: PreviewState;
  onOpen: (kind: PlanDocumentKind) => Promise<void>;
  onRefresh: () => void;
  onOpenReview: () => Promise<void>;
  onClear: () => void;
}

export interface ShellComposerProps {
  content?: ReactNode;
  onCreate: () => void;
  onCancel?: () => void;
}

export interface ShellRecommendationsProps {
  canFixWithAi: boolean;
  taskmasterReady: boolean;
  onOpen: (id: string) => void;
  onFixWithAi: (recommendation: WorkflowRecommendation) => void;
  onDraftInNewSession?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup: (recommendation: WorkflowRecommendation) => void;
}

export interface ShellPreferencesProps {
  value: ShellPreferences;
  jumpToSessionShortcut?: string | null;
  debugSettings: DebugSettings;
  desktopSessionNotifications?: boolean;
  onChange: (preferences: ShellPreferences) => void;
  onReset: () => Promise<boolean>;
  onOpenSettings: (section?: "tools" | "providers" | "recommendations") => void;
}

interface Props {
  inert?: boolean;
  workspace: ShellWorkspaceProps;
  sessions: ShellSessionsProps;
  navigation: ShellNavigationProps;
  review: ShellReviewProps;
  preview: ShellDocumentPreviewProps;
  composer: ShellComposerProps;
  recommendations: ShellRecommendationsProps;
  preferences: ShellPreferencesProps;
}

function focusRequestedTarget(root: HTMLElement, focusTarget: FocusTarget, onFocusTerminal: () => void): void {
  if (focusTarget.kind === "terminal") {
    const terminalFocus = root.querySelector<HTMLElement>("[data-shell-terminal-focus]");
    if (terminalFocus) {
      terminalFocus.focus({ preventScroll: true });
      onFocusTerminal();
      return;
    }
    focusShellFallback(root);
    return;
  }
  if (focusTarget.kind === "sessions") {
    const target = document.getElementById("sessions-list") ?? root.querySelector<HTMLElement>("[data-shell-sessions-heading]");
    if (target) target.focus({ preventScroll: true });
    else focusShellFallback(root);
    return;
  }
  const selector = focusTarget.kind === "review" ? "[data-shell-review-heading]" : "[data-shell-page-heading]";
  const targeted = root.querySelector<HTMLElement>(selector);
  if (targeted) targeted.focus({ preventScroll: true });
  else focusShellFallback(root);
}

function focusTerminalOrResume(
  root: HTMLElement,
  intent: ShellFocusIntent,
  workspaceGeneration: number,
  activeSessionId: string | undefined,
  onFocusTerminal: () => void,
): void {
  if (typeof intent === "object" && intent.workspaceGeneration === workspaceGeneration && intent.resumeSessionId === activeSessionId) {
    // Compact Sessions replaces the toolbar. Activate Resume after Terminal is visible.
    const resume = root.querySelector<HTMLButtonElement>(ENABLED_RESUME_BUTTON);
    if (resume) {
      resume.click();
      return;
    }
  }
  root.querySelector<HTMLElement>("[data-shell-terminal-focus]")?.focus({ preventScroll: true });
  onFocusTerminal();
}

function applyShellFocusIntent(options: {
  root: HTMLElement;
  intent: ShellFocusIntent;
  showComposer: boolean;
  workspaceGeneration: number;
  activeSessionId: string | undefined;
  focusTarget: FocusTarget | undefined;
  invokerRef: RefObject<HTMLElement | null>;
  invokerSelectorRef: RefObject<string | null>;
  onFocusTerminal: () => void;
}): void {
  const { root, intent, showComposer, workspaceGeneration, activeSessionId, focusTarget, invokerRef, invokerSelectorRef, onFocusTerminal } = options;
  if (intent === "composer" && showComposer) {
    root.querySelector<HTMLElement>("[data-shell-composer-focus]")?.focus({ preventScroll: true });
    return;
  }
  const isReturnIntent = intent === "return" || intent === "review-return" || intent === "document-return";
  if (isReturnIntent) {
    const returnTarget = resolveReturnTarget(root, invokerRef.current, invokerSelectorRef.current);
    if (returnTarget && returnTarget.getClientRects().length > 0) {
      returnTarget.focus({ preventScroll: true });
      invokerRef.current = null;
      invokerSelectorRef.current = null;
      return;
    }
  }
  if (intent === "sessions") { focusSessionsRegion(root); return; }
  if (intent === "terminal-heading" || intent === "document-return") { focusTerminalHeadingFallback(root); return; }
  if (intent === "terminal" || intent === "review-return" || typeof intent === "object") {
    focusTerminalOrResume(root, intent, workspaceGeneration, activeSessionId, onFocusTerminal);
    return;
  }
  if (intent === "return" && focusTarget) { focusRequestedTarget(root, focusTarget, onFocusTerminal); return; }
  focusShellFallback(root);
}

function useShellRoundTrip(workspaceGeneration: number, session: SessionInfo | null) {
  const roundTripRef = useRef<RoundTripState>(createRoundTripState());
  const reviewCaptureRef = useRef<(() => ReviewReadingPosition | null) | null>(null);
  const changesCaptureRef = useRef<(() => ChangesReadingPosition | null) | null>(null);
  const [reviewRestoreHandoff, setReviewRestoreHandoff] = useState<{
    attemptKey: number;
    restorePosition: ReviewReadingPosition | null;
    resetNotice: string | null;
  }>({ attemptKey: 0, restorePosition: null, resetNotice: null });
  const [changesRestoreHandoff, setChangesRestoreHandoff] = useState<{
    attemptKey: number;
    restorePosition: ChangesReadingPosition | null;
    resetNotice: string | null;
  }>({ attemptKey: 0, restorePosition: null, resetNotice: null });
  const currentScope = deriveRoundTripScope(workspaceGeneration, session);
  roundTripRef.current = syncRoundTripScope(roundTripRef.current, currentScope);

  const endRoundTrip = useCallback(() => {
    roundTripRef.current = clearRoundTrip();
    setReviewRestoreHandoff(prev => prev.restorePosition || prev.resetNotice ? { attemptKey: prev.attemptKey + 1, restorePosition: null, resetNotice: null } : prev);
    setChangesRestoreHandoff(prev => prev.restorePosition || prev.resetNotice ? { attemptKey: prev.attemptKey + 1, restorePosition: null, resetNotice: null } : prev);
  }, []);
  const registerReviewCapture = useCallback((capture: (() => ReviewReadingPosition | null) | null) => { reviewCaptureRef.current = capture; }, []);
  const registerChangesCapture = useCallback((capture: (() => ChangesReadingPosition | null) | null) => { changesCaptureRef.current = capture; }, []);
  const consumeReviewRestore = useCallback(() => {
    setReviewRestoreHandoff(prev => prev.restorePosition || prev.resetNotice ? { attemptKey: prev.attemptKey, restorePosition: null, resetNotice: null } : prev);
  }, []);
  const handleChangesScopeInvalidated = useCallback((_worktree: string, _branch: string, _reason: string) => {
    roundTripRef.current = invalidateRoundTripForScopeChange(roundTripRef.current, currentScope, null);
  }, [currentScope]);
  const reviewBridge = useMemo<ReviewRoundTripBridge>(() => ({
    attemptKey: reviewRestoreHandoff.attemptKey,
    restorePosition: reviewRestoreHandoff.restorePosition,
    resetNotice: reviewRestoreHandoff.resetNotice,
    registerCapture: registerReviewCapture,
    consumeRestore: consumeReviewRestore,
  }), [reviewRestoreHandoff, registerReviewCapture, consumeReviewRestore]);

  const enterReview = (): PlanDocumentKind | undefined => {
    const capturedChanges = changesCaptureRef.current?.() ?? null;
    const transition = enterReviewFromChanges(roundTripRef.current, currentScope, capturedChanges);
    roundTripRef.current = transition.state;
    setReviewRestoreHandoff(prev => ({ attemptKey: prev.attemptKey + 1, restorePosition: transition.restoreReview, resetNotice: transition.resetNotice }));
    return transition.restoreReview?.kind;
  };
  const enterChanges = () => {
    const capturedReview = reviewCaptureRef.current?.() ?? null;
    const transition = enterChangesFromReview(roundTripRef.current, currentScope, capturedReview);
    roundTripRef.current = transition.state;
    setChangesRestoreHandoff(prev => ({ attemptKey: prev.attemptKey + 1, restorePosition: transition.restoreChanges, resetNotice: transition.resetNotice }));
  };

  return { endRoundTrip, enterReview, enterChanges, reviewBridge, changesRestoreHandoff, registerChangesCapture, handleChangesScopeInvalidated };
}

function useShellJumpPicker(options: {
  workspaceGeneration: number;
  jumpWorkspaceKey: string;
  isSwitchingWorkspace: boolean;
  hasWorkspace: boolean;
  sessions: SessionInfo[];
  activeSessionId: string | null;
  rootRef: RefObject<HTMLDivElement | null>;
  onSelectSession: (id: string) => void;
  onFocusTerminalCommand: () => void;
}) {
  const { workspaceGeneration, jumpWorkspaceKey, isSwitchingWorkspace, hasWorkspace, sessions, activeSessionId, rootRef, onSelectSession, onFocusTerminalCommand } = options;
  const [jumpScope, setJumpScope] = useState<{ generation: number; workspaceKey: string } | null>(null);
  const jumpInvokerRef = useRef<HTMLElement | null>(null);
  const jumpRecentByWorkspace = useRef(new Map<string, string[]>());

  useEffect(() => {
    if (!jumpWorkspaceKey || !activeSessionId || !sessions.some(session => session.id === activeSessionId)) return;
    jumpRecentByWorkspace.current.set(jumpWorkspaceKey,
      rememberJumpSelection(jumpRecentByWorkspace.current.get(jumpWorkspaceKey) ?? [], activeSessionId, sessions));
  }, [jumpWorkspaceKey, activeSessionId, workspaceGeneration]);

  const openJump = () => {
    if (document.querySelector('dialog:modal, [role="dialog"][aria-modal="true"]')) return;
    const focused = document.activeElement;
    jumpInvokerRef.current = focused instanceof HTMLElement && focused !== document.body
      ? focused : rootRef.current?.querySelector<HTMLElement>('[data-shell-command="jump-to-session"]') ?? rootRef.current;
    setJumpScope({ generation: workspaceGeneration, workspaceKey: jumpWorkspaceKey });
  };
  const closeJump = (restoreFocus: boolean) => {
    setJumpScope(null);
    if (!restoreFocus) return;
    queueMicrotask(() => {
      const invoker = jumpInvokerRef.current;
      if (invoker?.isConnected) invoker.focus();
      else rootRef.current?.querySelector<HTMLElement>('[data-shell-command="jump-to-session"]')?.focus();
    });
  };
  const pickJump = (id: string) => {
    const current = orderedAllLoadedSessions(sessions);
    if (!current.some(item => item.id === id) || isSwitchingWorkspace
      || jumpScope?.generation !== workspaceGeneration || jumpScope.workspaceKey !== jumpWorkspaceKey) return;
    closeJump(false);
    onSelectSession(id);
    onFocusTerminalCommand();
  };
  const clearJump = useCallback(() => setJumpScope(null), []);
  const visible = jumpScope?.generation === workspaceGeneration && jumpScope.workspaceKey === jumpWorkspaceKey && !isSwitchingWorkspace && hasWorkspace;
  const recentIds = jumpRecentByWorkspace.current.get(jumpWorkspaceKey) ?? [];
  return { isOpen: jumpScope !== null, visible, recentIds, openJump, closeJump, pickJump, clearJump };
}

function useRecommendationExpansion(actionsScope: string, recommendationsPage: boolean, onOpen: (id: string) => void) {
  const [state, setState] = useState<{ scope: string; id: string | null; linkedId: string | null; focusPending: boolean }>({ scope: "", id: null, linkedId: null, focusPending: false });
  useEffect(() => {
    if (!recommendationsPage) setState(prev => prev.focusPending ? { ...prev, focusPending: false } : prev);
  }, [recommendationsPage]);
  const expandedId = state.scope === actionsScope ? state.id : null;
  const linkedId = state.scope === actionsScope ? state.linkedId : null;
  const toggle = (id: string) => setState(prev => ({
    scope: actionsScope,
    id: prev.scope === actionsScope && prev.id === id ? null : id,
    linkedId: prev.scope === actionsScope ? prev.linkedId : null,
    focusPending: false,
  }));
  const open = (id: string) => {
    setState({ scope: actionsScope, id, linkedId: id, focusPending: true });
    onOpen(id);
  };
  const handleFocusHandled = (id: string) => setState(prev =>
    prev.scope === actionsScope && prev.id === id && prev.focusPending ? { ...prev, focusPending: false } : prev);
  return { expandedId, linkedId, focusPending: state.focusPending, toggle, open, handleFocusHandled };
}

function useUnpinnedInspectorDismiss(options: {
  showInspector: boolean;
  inspector: InspectorDestination | null;
  inspectorPinned: boolean | undefined;
  rootRef: RefObject<HTMLDivElement | null>;
  beginNavigation: () => number;
  onInspect: (destination: InspectorDestination | null) => void;
  controller: ShellNavigationController | undefined;
}): void {
  const { showInspector, inspector, inspectorPinned, rootRef, beginNavigation, onInspect, controller } = options;
  useEffect(() => {
    if (!showInspector || inspectorPinned) return;
    let focusFrame = 0;
    const dismissInspector = () => { beginNavigation(); onInspect(null); };
    const dismissOutsideInspector = (event: PointerEvent) => {
      cancelAnimationFrame(focusFrame);
      const target = event.target;
      if (!(target instanceof Element) || target.closest(`.shell-inspector-host, dialog, [role="dialog"], [data-shell-command="${inspector}"]`)) return;
      // Let the clicked surface receive focus and perform its own action.
      dismissInspector();
    };
    const revealToolbarFocus = (event: KeyboardEvent) => {
      if (event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey) return;
      const previous = document.activeElement;
      cancelAnimationFrame(focusFrame);
      // Check after Chromium has moved focus in response to Tab.
      focusFrame = requestAnimationFrame(() => {
        if (isToolbarControlCoveredByOverlay(rootRef.current, document.activeElement, previous)) dismissInspector();
      });
    };
    document.addEventListener("pointerdown", dismissOutsideInspector, true);
    document.addEventListener("keydown", revealToolbarFocus, true);
    return () => {
      cancelAnimationFrame(focusFrame);
      document.removeEventListener("pointerdown", dismissOutsideInspector, true);
      document.removeEventListener("keydown", revealToolbarFocus, true);
    };
  }, [showInspector, inspector, inspectorPinned, onInspect, controller]);
}

function useShellFocusEffects(options: {
  rootRef: RefObject<HTMLDivElement | null>;
  focusIntent: RefObject<ShellFocusIntent | null>;
  invokerRef: RefObject<HTMLElement | null>;
  invokerSelectorRef: RefObject<string | null>;
  focusTick: number;
  showComposer: boolean;
  showTerminal: boolean;
  showSessionsPage: boolean;
  temporaryUtility: boolean;
  showInspector: boolean;
  reviewing: boolean;
  reviewError: boolean | undefined;
  inspector: InspectorDestination | null;
  previewActivation: number;
  workspaceGeneration: number;
  activeSessionId: string | undefined;
  focusTarget: FocusTarget | undefined;
  onFocusTerminal: () => void;
}): void {
  const {
    rootRef, focusIntent, invokerRef, invokerSelectorRef, focusTick, showComposer, showTerminal,
    showSessionsPage, temporaryUtility, showInspector, reviewing, reviewError, inspector,
    previewActivation, workspaceGeneration, activeSessionId, focusTarget, onFocusTerminal,
  } = options;
  useLayoutEffect(() => {
    const intent = focusIntent.current;
    focusIntent.current = null;
    const root = rootRef.current;
    if (!root) return;
    if (!intent) {
      // A responsive transition may remove the focused page or region.
      if (document.activeElement === document.body) focusShellFallback(root);
      return;
    }
    applyShellFocusIntent({ root, intent, showComposer, workspaceGeneration, activeSessionId, focusTarget, invokerRef, invokerSelectorRef, onFocusTerminal });
  }, [focusTick, showTerminal, showSessionsPage, temporaryUtility, showInspector, focusTarget, onFocusTerminal]);
  useLayoutEffect(() => {
    if (showComposer) rootRef.current?.querySelector<HTMLElement>("[data-shell-composer-focus]")?.focus({ preventScroll: true });
  }, [showComposer]);
  useLayoutEffect(() => {
    if (reviewing) rootRef.current?.querySelector<HTMLElement>("[data-shell-review-heading]")?.focus({ preventScroll: true });
  }, [reviewing]);
  useLayoutEffect(() => {
    if (inspector === "document" && (showInspector || temporaryUtility)) {
      rootRef.current?.querySelector<HTMLElement>("[data-shell-page-heading]")?.focus({ preventScroll: true });
    }
  }, [inspector, previewActivation, showInspector, temporaryUtility]);
  useLayoutEffect(() => {
    // Retry removes its focused button; recover focus without stealing it from an inspector.
    if (reviewing && !reviewError && document.activeElement === document.body) {
      rootRef.current?.querySelector<HTMLElement>("[data-shell-review-heading]")?.focus({ preventScroll: true });
    }
  }, [reviewing, reviewError]);
}

function useAutoArchiveBannerAction(onAction: ShellSessionsProps["onAction"]) {
  const [pendingIds, setPendingIds] = useState<Set<string>>(() => new Set());
  const isPending = (sessionId: string) => pendingIds.has(sessionId);
  const runAction = (sessionId: string, token: string | null | undefined, action: "favorite" | "archive", fallbackError: string) => {
    if (!onAction || !token || pendingIds.has(sessionId)) return;
    setPendingIds(current => new Set(current).add(sessionId));
    void onAction(sessionId, action, token)
      .catch((error: unknown) => pushToast("error", error instanceof Error ? error.message : fallbackError))
      .finally(() => {
        setPendingIds(current => {
          if (!current.has(sessionId)) return current;
          const next = new Set(current);
          next.delete(sessionId);
          return next;
        });
      });
  };
  return { isPending, runAction };
}

interface ShellCommandContext {
  props: Readonly<Props>;
  rootRef: RefObject<HTMLDivElement | null>;
  invokerRef: RefObject<HTMLElement | null>;
  invokerSelectorRef: RefObject<string | null>;
  reviewInvoker: RefObject<{ element: HTMLElement | null; selector: string | null } | null>;
  documentInvokerSessionId: RefObject<string | null>;
  previewReadingPosition: RefObject<PreviewReadingPosition | null>;
  creationReturn: RefObject<{ inspector: InspectorDestination | null; sessionsPage: boolean } | null>;
  session: SessionInfo | null;
  actionsScope: string;
  layout: ReturnType<typeof computeShellLayout>;
  compact: boolean;
  sessionsPage: boolean;
  showSessionsPage: boolean;
  showComposer: boolean;
  temporaryUtility: boolean;
  reviewing: boolean;
  showReview: boolean;
  changesPage: boolean;
  canResume: boolean;
  isResuming: boolean;
  sourcesReady: boolean;
  jumpOpen: boolean;
  openJump: () => void;
  clearJump: () => void;
  selectSession: (id: string) => void;
  endRoundTrip: () => void;
  enterReviewRoundTrip: () => PlanDocumentKind | undefined;
  enterChangesRoundTrip: () => void;
  setSessionsPage: (open: boolean) => void;
  setActionFocusRequest: (updater: (old: { scope: string; sequence: number }) => { scope: string; sequence: number }) => void;
  beginNavigation: () => number;
  isNavigationCurrent: (intent: number, generation: number) => boolean;
  requestFocus: (intent: ShellFocusIntent) => void;
}

function captureCommandInvoker(ctx: ShellCommandContext, command: ShellCommand): void {
  const element = document.activeElement;
  ctx.invokerRef.current = element instanceof HTMLElement && element !== document.body
    ? element
    : ctx.rootRef.current?.querySelector<HTMLElement>(`[data-shell-command="${command}"]`) ?? null;
  ctx.invokerSelectorRef.current = resolveInvokerSelector(ctx.invokerRef.current);
}

function closeShellPage(ctx: ShellCommandContext): void {
  ctx.beginNavigation();
  if (ctx.changesPage || !ctx.showReview) ctx.endRoundTrip();
  ctx.setSessionsPage(false);
  ctx.props.navigation.onInspect(null);
  if (ctx.changesPage) ctx.props.review.onClose?.();
  ctx.requestFocus(resolveClosePageFocusIntent(
    ctx.props.navigation.inspector,
    ctx.changesPage,
    ctx.documentInvokerSessionId.current === ctx.props.sessions.activeId,
  ));
}

function closeShellReviewPage(ctx: ShellCommandContext): void {
  ctx.endRoundTrip();
  ctx.invokerRef.current = ctx.reviewInvoker.current?.element ?? null;
  ctx.invokerSelectorRef.current = ctx.reviewInvoker.current?.selector ?? null;
  ctx.reviewInvoker.current = null;
  ctx.props.review.onClose?.();
  ctx.requestFocus("review-return");
}

function openShellTerminal(ctx: ShellCommandContext, intent: TerminalFocusIntent = "terminal"): void {
  ctx.endRoundTrip();
  ctx.props.review.onClose?.();
  ctx.creationReturn.current = null;
  ctx.props.composer.onCancel?.();
  ctx.setSessionsPage(false);
  ctx.props.navigation.onInspect(null);
  ctx.requestFocus(intent);
}

function runResetLayoutCommand(ctx: ShellCommandContext, intent: number): void {
  ctx.endRoundTrip();
  const generation = ctx.props.workspace.generation;
  void ctx.props.preferences.onReset().then(completed => {
    if (!completed || !ctx.isNavigationCurrent(intent, generation)) return;
    ctx.setSessionsPage(false);
    ctx.props.navigation.onInspect(null);
    ctx.props.preview.onClear();
    ctx.previewReadingPosition.current = null;
    ctx.requestFocus("terminal");
  });
}

function runReviewCommand(ctx: ShellCommandContext, directRoundTrip: boolean): void {
  const { workspace, review, composer, navigation } = ctx.props;
  if (!ctx.session?.hasOpenablePlan || !review.onOpen || workspace.backendStatus !== "connected" || workspace.isSwitching) return;
  const directFromChanges = directRoundTrip && ctx.changesPage && !ctx.showSessionsPage && !ctx.showComposer;
  let targetKind: PlanDocumentKind | undefined;
  if (directFromChanges) targetKind = ctx.enterReviewRoundTrip();
  else ctx.endRoundTrip();
  if (!ctx.reviewing) {
    captureCommandInvoker(ctx, "review");
    ctx.reviewInvoker.current = { element: ctx.invokerRef.current, selector: ctx.invokerSelectorRef.current };
  }
  ctx.creationReturn.current = null;
  ctx.setSessionsPage(false);
  composer.onCancel?.();
  navigation.onInspect(null);
  if (ctx.reviewing) ctx.requestFocus("page");
  else review.onOpen(targetKind);
}

function runNewSessionCommand(ctx: ShellCommandContext): void {
  ctx.endRoundTrip();
  if (!ctx.creationReturn.current) {
    ctx.creationReturn.current = { inspector: ctx.props.navigation.inspector, sessionsPage: ctx.sessionsPage };
    ctx.invokerRef.current = ctx.rootRef.current?.querySelector<HTMLElement>("[data-shell-create]") ?? null;
    ctx.invokerSelectorRef.current = "[data-shell-create]";
  }
  ctx.setSessionsPage(false);
  ctx.props.navigation.onInspect(null);
  ctx.requestFocus("composer");
}

function runCancelNewSessionCommand(ctx: ShellCommandContext): void {
  ctx.endRoundTrip();
  const target = ctx.creationReturn.current;
  ctx.creationReturn.current = null;
  ctx.props.composer.onCancel?.();
  ctx.setSessionsPage(target?.sessionsPage ?? false);
  ctx.props.navigation.onInspect(target?.inspector ?? null);
  ctx.requestFocus(target?.sessionsPage ? "sessions" : "return");
}

function runSessionsCommand(ctx: ShellCommandContext, toggleSessions: boolean): void {
  const focused = document.getElementById("sessions-list")?.contains(document.activeElement) === true;
  const shouldCollapse = focused || toggleSessions;
  if (ctx.compact) {
    if (ctx.sessionsPage && shouldCollapse) { closeShellPage(ctx); return; }
    ctx.endRoundTrip();
    captureCommandInvoker(ctx, "sessions");
    ctx.setSessionsPage(true);
    ctx.props.navigation.onInspect(null);
    ctx.requestFocus("sessions");
    return;
  }
  if (ctx.layout.sessionsVisible && shouldCollapse) {
    ctx.props.preferences.onChange({ ...ctx.props.preferences.value, sessionsVisible: false });
    ctx.requestFocus(ctx.temporaryUtility ? "page" : "terminal");
    return;
  }
  captureCommandInvoker(ctx, "sessions");
  ctx.props.preferences.onChange({ ...ctx.props.preferences.value, sessionsVisible: true });
  ctx.requestFocus("sessions");
}

function prepareChangesNavigation(ctx: ShellCommandContext, directRoundTrip: boolean): void {
  const leavingReview = ctx.showReview || (!!ctx.props.review.loading && !ctx.changesPage && !ctx.temporaryUtility && !ctx.showComposer && !ctx.showSessionsPage);
  if (directRoundTrip && leavingReview) ctx.enterChangesRoundTrip();
  else ctx.endRoundTrip();
  ctx.props.review.onClose?.();
  ctx.props.composer.onCancel?.();
  ctx.creationReturn.current = null;
}

function runInspectorCommand(ctx: ShellCommandContext, command: InspectorDestination, reveal: boolean, directRoundTrip: boolean): void {
  const { workspace, navigation, preview } = ctx.props;
  if (command === "recommendations" && !reveal && !shouldShowRecommendationsPanel(Boolean(workspace.info))) return;
  if (command === "actions" && !reveal && !workspace.info) return;
  if (command === "document") {
    if (!preview.state.target) return;
    navigation.onInspect("document");
    if (workspace.backendStatus === "connected") preview.onRefresh();
    ctx.requestFocus("page");
    return;
  }
  if (navigation.inspector === command && !reveal) { closeShellPage(ctx); return; }
  if (command === "changes") {
    const worktreeRemoved = ctx.session?.managedWorktree?.cleanupStatus === "removed";
    if (!ctx.session || !(ctx.session.repoRoot || ctx.session.branch) || worktreeRemoved) return;
  }
  // Preserve the original invoker when changing utilities inside a temporary page.
  if (!navigation.inspector && !ctx.sessionsPage) captureCommandInvoker(ctx, command);
  if (command === "changes") prepareChangesNavigation(ctx, directRoundTrip);
  else if (command !== "details" || ctx.changesPage || ctx.layout.inspectorPage) ctx.endRoundTrip();
  ctx.setSessionsPage(false);
  navigation.onInspect(command);
  ctx.requestFocus("page");
}

function hasBlockingModalDialog(ignoreJumpPicker = false): boolean {
  const selector = ignoreJumpPicker
    ? 'dialog:modal:not(.session-jump-backdrop), [role="dialog"][aria-modal="true"]:not(.session-jump-backdrop)'
    : 'dialog:modal, [role="dialog"][aria-modal="true"]';
  return Boolean(document.querySelector(selector));
}

function runJumpToNextAttentionCommand(ctx: ShellCommandContext): void {
  const { workspace, sessions } = ctx.props;
  if (!workspace.info || workspace.isSwitching || !ctx.sourcesReady) return;
  if (hasBlockingModalDialog(true)) return;
  const sourceStatus = sessions.sourceStatus ?? "loading";
  if (sourceStatus !== "ready" && sourceStatus !== "partial") {
    pushToast("info", sourceStatus === "loading" ? "Session list is still loading." : "Session list is unavailable.");
    return;
  }
  const targetId = selectNextAttentionSessionId(sessions.items, sessions.activeId);
  if (!targetId) {
    pushToast("info", "No live sessions need attention.");
    return;
  }
  ctx.selectSession(targetId);
  openShellTerminal(ctx, "terminal");
}

function dispatchShellCommand(ctx: ShellCommandContext, command: ShellCommand, reveal = false, toggleSessions = false, directRoundTrip = true): void {
  if (command === "jump-to-session") { ctx.openJump(); return; }
  if (command === "jump-to-next-attention-session") {
    if (hasBlockingModalDialog(true)) return;
    if (ctx.jumpOpen) ctx.clearJump();
    runJumpToNextAttentionCommand(ctx);
    return;
  }
  if ((command === "review" || command === "changes" || command === "actions" || command === "next-action") && hasBlockingModalDialog(true)) {
    return;
  }
  if (ctx.jumpOpen) ctx.clearJump();
  const intent = ctx.beginNavigation();
  switch (command) {
    case "next-action":
      if (!ctx.props.workspace.info) return;
      ctx.endRoundTrip();
      if (!ctx.props.navigation.inspector && !ctx.sessionsPage) captureCommandInvoker(ctx, command);
      ctx.setSessionsPage(false);
      ctx.props.navigation.onInspect("actions");
      ctx.setActionFocusRequest(old => ({ scope: ctx.actionsScope, sequence: old.sequence + 1 }));
      return;
    case "reset-layout": runResetLayoutCommand(ctx, intent); return;
    case "review": runReviewCommand(ctx, directRoundTrip); return;
    case "new-session": runNewSessionCommand(ctx); return;
    case "cancel-new-session": runCancelNewSessionCommand(ctx); return;
    case "terminal": openShellTerminal(ctx); return;
    case "sessions": runSessionsCommand(ctx, toggleSessions); return;
    default: runInspectorCommand(ctx, command, reveal, directRoundTrip);
  }
}

function openDetailsPlanReview(ctx: ShellCommandContext, kind?: PlanDocumentKind): void {
  if (!kind) { dispatchShellCommand(ctx, "review", false, false, false); return; }
  const { workspace, review, composer, navigation } = ctx.props;
  if (workspace.backendStatus !== "connected" || workspace.isSwitching || !review.onOpen) return;
  ctx.endRoundTrip();
  captureCommandInvoker(ctx, "review");
  ctx.reviewInvoker.current = { element: ctx.invokerRef.current, selector: ctx.invokerSelectorRef.current };
  ctx.setSessionsPage(false);
  composer.onCancel?.();
  if (ctx.layout.inspectorPage) navigation.onInspect(null);
  review.onOpen(kind);
}

function openDetailsPlanPreview(ctx: ShellCommandContext, kind: PlanDocumentKind): void {
  const { workspace, sessions, preview } = ctx.props;
  if (workspace.backendStatus !== "connected" || workspace.isSwitching) return;
  captureCommandInvoker(ctx, "document");
  ctx.documentInvokerSessionId.current = sessions.activeId;
  void preview.onOpen(kind).catch(() => pushToast("error", "This document is unavailable."));
}

function openActionSession(ctx: ShellCommandContext, id: string): void {
  const { sessions, navigation } = ctx.props;
  if (!ctx.sourcesReady || (sessions.sourceStatus !== "ready" && sessions.sourceStatus !== "partial") || !sessions.items.some(s => s.id === id)) return;
  sessions.onSelect(id);
  navigation.onInspect(null);
  ctx.setSessionsPage(false);
  ctx.requestFocus("terminal");
}

function ShellUtilityHeader(props: Readonly<{
  temporary: boolean;
  inspector: InspectorDestination | null;
  previewTarget: PreviewState["target"];
  workspaceInfo: WorkspaceInfo | null;
  hasComposer: boolean;
  reviewing: boolean;
  inspectorPinned: boolean | undefined;
  onRunCommand: (command: ShellCommand, reveal?: boolean) => void;
  onTogglePin: () => void;
  onClose: () => void;
}>) {
  const { temporary, inspector, previewTarget, workspaceInfo, hasComposer, reviewing, inspectorPinned, onRunCommand, onTogglePin, onClose } = props;
  const heading = resolveUtilityHeading(inspector, previewTarget);
  const pinLabel = inspectorPinned ? "Unpin inspector" : "Pin inspector";
  const returnLabel = temporary ? resolveUtilityReturnLabel(Boolean(workspaceInfo), hasComposer, reviewing) : "Close inspector";
  const scope = inspector === "actions" ? "Workspace: " + (workspaceInfo?.path ?? "No workspace") : undefined;
  const title = <h2 data-shell-page-heading tabIndex={-1} title={scope ?? heading} aria-description={scope}>{heading}</h2>;
  return <header className="shell-region-header">
    {previewTarget && (inspector === "details" || inspector === "document")
      ? <ToolbarCommands variant="panel" context={title}>
          <div className="shell-panel-modes" role="group" aria-label="Right panel content">
            <button type="button" data-shell-mode="details" aria-pressed={inspector === "details"} onClick={() => onRunCommand("details", true)}>Details</button>
            <button type="button" data-shell-mode="document" aria-pressed={inspector === "document"} onClick={() => onRunCommand("document", true)}>Document</button>
          </div>
        </ToolbarCommands>
      : title}
    {scope && <span className="shell-utility-scope" title={scope}>{scope}</span>}
    {!temporary && <button type="button" data-shell-pin aria-pressed={!!inspectorPinned}
      aria-label={pinLabel} title={pinLabel} onClick={onTogglePin}>
      {inspectorPinned ? <PinOff size={15} aria-hidden="true" /> : <Pin size={15} aria-hidden="true" />}
    </button>}
    <button type="button" data-shell-return onClick={onClose}
      aria-label={returnLabel} title={returnLabel}>
      {temporary ? returnLabel : <X size={16} aria-hidden="true" />}
    </button>
  </header>;
}

function ShellNavigationButtons(props: Readonly<{
  hasWorkspace: boolean;
  showRecommendations: boolean;
  inspector: InspectorDestination | null;
  skillsPage: boolean;
  iconOnly?: boolean;
  onCreate: () => void;
  onRunCommand: (command: ShellCommand) => void;
}>) {
  const { hasWorkspace, showRecommendations, inspector, skillsPage, iconOnly = false, onCreate, onRunCommand } = props;
  return <>
    {hasWorkspace && <button type="button" data-shell-create aria-label="New session" title={iconOnly ? "New session" : undefined} onClick={onCreate}><Plus size={16} aria-hidden="true" />{!iconOnly && "New session"}</button>}
    {showRecommendations && <button type="button" data-shell-command="recommendations" aria-label="Recommendations" title={iconOnly ? "Recommendations" : undefined} aria-expanded={inspector === "recommendations"} onClick={() => onRunCommand("recommendations")}><Lightbulb size={16} aria-hidden="true" />{!iconOnly && "Recommendations"}</button>}
    <button type="button" data-shell-command="skills" aria-label="Skills" title={iconOnly ? "Skills" : undefined} aria-expanded={skillsPage} onClick={() => onRunCommand("skills")}><BookOpen size={16} aria-hidden="true" />{!iconOnly && "Skills"}</button>
  </>;
}

function ShellSessionControls(props: Readonly<{
  shell: Readonly<Props>;
  showComposer: boolean;
  showTerminal: boolean;
  sourcesReady: boolean;
  compact: boolean;
  actionsScope: string;
  session: SessionInfo | null;
  canResume: boolean;
  isResuming: boolean;
  reviewing: boolean;
  changesPage: boolean;
  onResumeWarningOpenChange: (open: boolean) => void;
  onRunCommand: (command: ShellCommand) => void;
}>) {
  const { shell, showComposer, showTerminal, sourcesReady, compact, actionsScope, session, canResume, isResuming, reviewing, changesPage, onResumeWarningOpenChange, onRunCommand } = props;
  const { workspace, sessions, review } = shell;
  const workspaceIdentity = workspace.info?.workspaceIdentity || workspace.info?.path || "";
  const alive = isSessionAlive(session);
  const showCopyPrompt = showTerminal && sourcesReady && alive && session?.attention === "idle";
  const showAttachImage = showTerminal && sourcesReady && Boolean(session && workspace.info) && alive && !isSessionStarting(session);
  const worktreeRemoved = session?.managedWorktree?.cleanupStatus === "removed";
  const changesDisabled = !(session?.repoRoot || session?.branch) || worktreeRemoved;
  const changesTitle = worktreeRemoved ? `Managed worktree was removed on archive; Git branch ${session.managedWorktree?.branch} is preserved.` : undefined;
  return <div className="shell-session-controls" role="group" aria-label="Session controls">
    {!showComposer && session && workspace.info && <SessionAppMenu key={`${workspace.generation}:${session.id}:${sourcesReady}`}
      workspacePath={workspaceIdentity} session={session} builtin={sessions.harnesses.some(h => h.id === session.harnessId && h.origin === "builtin")}
      disabled={!sourcesReady} compact={compact} />}
    {showCopyPrompt && session && <CopyContinuationPrompt key={`copy-prompt:${actionsScope}:${session.id}`} onCopied={sessions.onFocusTerminal} />}
    {showAttachImage && session && <AttachTerminalImageButton key={`attach-image:${actionsScope}:${session.id}`}
      sessionId={session.id} workspaceIdentity={workspaceIdentity}
      disabled={workspace.isSwitching || workspace.backendStatus !== "connected"} onError={message => pushToast("error", message)} />}
    {!showComposer && canResume && session && <ResumeChooser key={`${workspace.generation}:${session.id}`} header compact={compact}
      pending={isResuming} options={resumeChoices(session)} onWarningOpenChange={onResumeWarningOpenChange} onSelect={option => sessions.onResume(session.id, option.strategy)} />}
    {session?.hasOpenablePlan && review.onOpen && !showComposer && <button type="button" data-shell-command="review"
      aria-pressed={reviewing} disabled={review.loading || workspace.backendStatus !== "connected" || workspace.isSwitching}
      onClick={() => onRunCommand("review")}><FileText size={16} aria-hidden="true" />{review.loading ? "Opening Review…" : "Review"}</button>}
    {!showComposer && session && <button type="button" data-shell-command="changes" aria-expanded={changesPage}
      disabled={changesDisabled} title={changesTitle} onClick={() => onRunCommand("changes")}><GitCompare size={16} aria-hidden="true" />Changes</button>}
    {(!showTerminal || review.loading) && <button type="button" data-shell-command="terminal" onClick={() => onRunCommand("terminal")}><Terminal size={16} aria-hidden="true" />Terminal</button>}
  </div>;
}

function ToolbarCount({ source, value }: Readonly<{ source: "sessions" | "recommendations"; value: string }>) {
  const attention = source === "sessions";
  const Icon = attention ? CircleAlert : Lightbulb;
  const compact = value === "loading" ? "..." : value === "unavailable" ? "?" : value.replace(" known (partial)", "+");
  return <span data-actions-source={source}>
    <Icon size={14} /><span>{attention ? "Attention" : "Recommendations"}</span>
    <strong data-compact={compact}>{value}</strong>
  </span>;
}

function RecommendationsContext({ path, returnLabel, onClose }: Readonly<{
  path?: string;
  returnLabel: string;
  onClose: () => void;
}>) {
  const scope = `Workspace: ${path ?? "No workspace"}`;
  return <div className="shell-context shell-recommendations-context">
    <button type="button" data-shell-return aria-label={returnLabel} title={returnLabel} onClick={onClose}>
      <ArrowLeft size={17} aria-hidden="true" />
    </button>
    <h1 data-shell-terminal-focus data-shell-page-heading tabIndex={-1} title={scope} aria-description={scope}>Recommendations</h1>
    <span className="shell-utility-scope" title={scope}>{scope}</span>
  </div>;
}

function ShellToolbarContext(props: Readonly<{
  showComposer: boolean;
  skillsPage: boolean;
  temporaryUtility: boolean;
  inspector: InspectorDestination | null;
  showReview: boolean;
  session: SessionInfo | null;
  harnesses: HarnessConfig[];
}>) {
  const { showComposer, skillsPage, temporaryUtility, inspector, showReview, session, harnesses } = props;
  const toolbarTitle = resolveToolbarTitle(showComposer, skillsPage, session?.label);
  const toolbarSurface = resolveToolbarSurface(temporaryUtility, inspector, showReview);
  const toolbarToolLabel = session ? harnessDisplayName(harnesses, sessionCodingTool(session)) || "Unknown coding tool" : "No session selected";
  const toolbarScopeLabel = temporaryUtility && inspector === "actions" ? "Workspace" : toolbarToolLabel;
  const staticSubtitle = resolveToolbarStaticSubtitle(showComposer, skillsPage);
  return <div className="shell-context">
    <h1 data-shell-terminal-focus tabIndex={-1} title={toolbarTitle}>{toolbarTitle}</h1>
    <span className="shell-context-scope" title={staticSubtitle ? undefined : toolbarScopeLabel}>
      {staticSubtitle ?? <><strong className="shell-context-surface">{toolbarSurface}</strong>{" \u00b7 "}{toolbarScopeLabel}</>}
    </span>
  </div>;
}

function ShellNavigationMenu(props: Readonly<{
  workspaceGeneration: number;
  menuRef: RefObject<HTMLDetailsElement | null>;
  popoverRef: RefObject<HTMLDivElement | null>;
  workspaceNavigation: ReactNode;
  settingsAndStatus: ReactNode;
  onToggleOpen: (open: boolean) => void;
}>) {
  const { workspaceGeneration, menuRef, popoverRef, workspaceNavigation, settingsAndStatus, onToggleOpen } = props;
  const handleMenuClick = (event: ReactMouseEvent<HTMLDetailsElement>) => {
    if ((event.target as Element).closest("[data-shell-command], [data-shell-create], [data-shell-settings], .workspace-history-row-open, .workspace-history-other-folder")) {
      event.currentTarget.open = false;
      event.currentTarget.querySelector("summary")?.focus();
    }
  };
  const handleMenuKeyDown = (event: ReactKeyboardEvent<HTMLDetailsElement>) => {
    if (event.key !== "Escape" || event.currentTarget.querySelector(".workspace-history-panel")) return;
    event.preventDefault(); event.stopPropagation();
    event.currentTarget.open = false;
    event.currentTarget.querySelector("summary")?.focus();
  };
  return <details ref={menuRef} key={workspaceGeneration} className="shell-navigation-menu"
    onToggle={event => onToggleOpen(event.currentTarget.open)} onClick={handleMenuClick} onKeyDown={handleMenuKeyDown}>
    <summary aria-label="Workspace" title="Workspace"><Folder size={16} aria-hidden="true" /><span>Workspace</span><ChevronDown size={14} aria-hidden="true" /></summary>
    <div ref={popoverRef} className="shell-navigation-popover">{workspaceNavigation}<footer className="shell-sidebar-footer">{settingsAndStatus}</footer></div>
  </details>;
}

function ShellSidebarRail(props: Readonly<{
  backendStatus: string;
  navigationButtons: ReactNode;
  onExpandSessions: () => void;
  onOpenSettings: () => void;
}>) {
  const { backendStatus, navigationButtons, onExpandSessions, onOpenSettings } = props;
  return <aside className="shell-sidebar-rail" aria-label="Collapsed sidebar" data-shell-region="rail">
    <nav className="shell-sidebar-navigation" aria-label="Workspace navigation">
      <button type="button" data-shell-command="sessions" aria-label="Expand sidebar" title="Expand sidebar" aria-expanded={false} onClick={onExpandSessions}><PanelLeft size={17} aria-hidden="true" /></button>
      {navigationButtons}
    </nav>
    <footer className="shell-sidebar-footer">
      <button type="button" data-shell-settings aria-label="Settings" title="Settings" onClick={onOpenSettings}><Settings size={16} aria-hidden="true" /></button>
      {backendStatus !== "picker" && <span className={`shell-connection ${backendStatus === "connected" ? "ok" : "warn"}`} role="img" aria-label={`Connection: ${backendStatus}`} title={`Connection: ${backendStatus}`}><span aria-hidden="true" /></span>}
    </footer>
  </aside>;
}

function ShellUtilityContent(props: Readonly<{
  shell: Readonly<Props>;
  session: SessionInfo | null;
  knownSessionIds: KnownSessionIds | undefined;
  actionsScope: string;
  actionsModel: ReturnType<typeof buildActionsOverview>;
  actionFocusRequest: { scope: string; sequence: number };
  actionInspection: { scope: string; row: ActionRow | null };
  recommendationSource: ReturnType<typeof useActionsRecommendations>;
  recommendationExpansion: ReturnType<typeof useRecommendationExpansion>;
  previewReadingPosition: RefObject<PreviewReadingPosition | null>;
  roundTrip: ReturnType<typeof useShellRoundTrip>;
  onOpenPreviewReview: () => void;
  onDetailsResumeWarningOpenChange: (open: boolean) => void;
  onReviewChanges: () => void;
  onReviewPlan: (kind?: PlanDocumentKind) => void;
  onPreviewPlan: (kind: PlanDocumentKind) => void;
  onInspectAction: (row: ActionRow | null) => void;
  onActionFocusHandled: () => void;
  onOpenActionSession: (id: string) => void;
}>) {
  const {
    shell, session, knownSessionIds, actionsScope, actionsModel, actionFocusRequest, actionInspection,
    recommendationSource, recommendationExpansion, previewReadingPosition, roundTrip,
    onOpenPreviewReview, onDetailsResumeWarningOpenChange, onReviewChanges, onReviewPlan, onPreviewPlan,
    onInspectAction, onActionFocusHandled, onOpenActionSession,
  } = props;
  const { workspace, sessions, navigation, review, preview, recommendations, preferences } = shell;
  const isSwitchingWorkspace = workspace.isSwitching;
  const workspacePath = workspace.info?.workspaceIdentity ?? workspace.info?.path ?? null;

  switch (navigation.inspector) {
    case "skills":
      return <SkillsSettings currentWorkspacePath={isSwitchingWorkspace ? null : workspacePath} />;
    case "document":
      return <DocumentPreview preview={preview.state} position={previewReadingPosition} onRefresh={preview.onRefresh} onOpenReview={onOpenPreviewReview} />;
    case "changes":
      return <GitChangesPanel
        key={`${workspace.generation}:${sessions.activeId}:${session?.repoRoot ?? ""}:${session?.worktreeBinding?.root ?? ""}:${session?.worktreeBinding?.commonDir ?? ""}:${roundTrip.changesRestoreHandoff.attemptKey}`}
        session={session} restorePosition={roundTrip.changesRestoreHandoff.restorePosition} initialResetNotice={roundTrip.changesRestoreHandoff.resetNotice}
        onCaptureRef={roundTrip.registerChangesCapture} onScopeInvalidated={roundTrip.handleChangesScopeInvalidated} />;
    case "details":
      return <SessionDetailPanel key={workspace.generation} sessions={sessions.items}
        workspaceIdentity={isSwitchingWorkspace ? undefined : workspace.info?.workspaceIdentity} onTitleUpdated={sessions.onTitleUpdated}
        visibleSessionId={navigation.visibleSubjectId} captureSelectionId={sessions.activeId} harnesses={sessions.harnesses}
        onResumeWarningOpenChange={onDetailsResumeWarningOpenChange} onReviewChanges={onReviewChanges} onReviewPlan={onReviewPlan} onPreviewPlan={onPreviewPlan}
        onRequestPlanReview={review.onRequestPlanReview} resumingSessionIds={sessions.resumingIds} onResumeSession={sessions.onResume}
        onContinueInFreshSession={sessions.onContinueInFreshSession} onApplyDebugAttention={sessions.onApplyDebugAttention}
        actionsEnabled={workspace.backendStatus === "connected" && !isSwitchingWorkspace} onSessionAction={sessions.onAction}
        onRemoveManagedWorktree={sessions.onRemoveManagedWorktree} onOpenSettings={() => preferences.onOpenSettings("providers")}
        onOpenRecommendation={recommendationExpansion.open} showDebugMetadata={preferences.debugSettings.showSessionIds} />;
    case "actions":
      return <ActionsOverview key={actionsScope} model={actionsModel} focusRequest={actionFocusRequest.scope === actionsScope ? actionFocusRequest.sequence : 0}
        inspected={actionInspection.scope === actionsScope ? actionInspection.row : null}
        onInspectAction={onInspectAction} onFocusHandled={onActionFocusHandled}
        onOpenSession={onOpenActionSession} onOpenRecommendation={recommendationExpansion.open} />;
    default:
      return <RecommendationsPanel hasWorkspace={!!workspace.info && !isSwitchingWorkspace}
        workspacePath={workspace.info?.workspaceIdentity ?? null} recommendationSource={recommendationSource}
        taskmasterReady={recommendations.taskmasterReady} canFixWithAi={recommendations.canFixWithAi && eligibleFixTargetSessions(sessions.items).length > 0}
        knownSessionIds={knownSessionIds} onSelectSession={sessions.onSelect} onFixWithAi={recommendations.onFixWithAi} onDraftInNewSession={recommendations.onDraftInNewSession} onRunCleanup={recommendations.onRunCleanup}
        onOpenSettings={() => preferences.onOpenSettings("recommendations")} onOpenPrivacySettings={() => preferences.onOpenSettings("providers")}
        focusedRecommendationId={recommendationExpansion.linkedId} expandedRecommendationId={recommendationExpansion.expandedId}
        onOpenRecommendation={recommendationExpansion.open}
        onToggleRecommendation={recommendationExpansion.toggle}
        focusRecommendationId={recommendationExpansion.focusPending ? recommendationExpansion.expandedId : null}
        onRecommendationFocusHandled={recommendationExpansion.handleFocusHandled} />;
  }
}

function useShellElementWidth(rootRef: RefObject<HTMLDivElement | null>): number {
  const [width, setWidth] = useState(() => window.innerWidth);
  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    const measure = () => setWidth(root.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    return () => observer.disconnect();
  }, []);
  return width;
}

function useNavigationIntent(
  controller: ShellNavigationController | undefined,
  workspaceGenerationRef: RefObject<number>,
) {
  const fallbackIntent = useRef(0);
  const beginNavigation = () => controller ? controller.beginNavigationIntent() : ++fallbackIntent.current;
  const isNavigationCurrent = (intent: number, generation: number) => controller
    ? controller.isNavigationIntentCurrent(intent, generation)
    : fallbackIntent.current === intent && workspaceGenerationRef.current === generation;
  return { beginNavigation, isNavigationCurrent };
}

function useShellLifecycleEffects(
  backendStatus: string,
  visibility: {
    showSessions: boolean;
    showTerminal: boolean;
    showInspector: boolean;
    temporaryUtility: boolean;
    inspector: InspectorDestination | null;
    showReview: boolean;
  },
): void {
  const { showSessions, showTerminal, showInspector, temporaryUtility, inspector, showReview } = visibility;
  useEffect(() => {
    // Hidden terminal presentation has no CenterPanel effect to observe backend loss.
    if (backendStatus !== "connected") disposeAllTerminals();
  }, [backendStatus]);
  useEffect(() => {
    for (const [id, visible] of Object.entries({
      sessions: showSessions, terminal: showTerminal,
      detail: inspector === "details" && (showInspector || temporaryUtility),
      recommendations: inspector === "recommendations" && (showInspector || temporaryUtility),
      review: showReview,
    })) {
      window.orkworks.notifyPanelVisibility(id, visible);
    }
  }, [showSessions, showTerminal, showInspector, temporaryUtility, inspector, showReview]);
}

function activateShellSession(ctx: ShellCommandContext, visibleSessionId?: string): void {
  ctx.beginNavigation();
  const shouldResume = Boolean(visibleSessionId && visibleSessionId === ctx.session?.id && ctx.canResume && !ctx.isResuming);
  const intent: TerminalFocusIntent = shouldResume && visibleSessionId
    ? { resumeSessionId: visibleSessionId, workspaceGeneration: ctx.props.workspace.generation }
    : "terminal";
  openShellTerminal(ctx, intent);
}

function handleShellLayoutKeyDown(
  event: ReactKeyboardEvent<HTMLDivElement>,
  showSessionsPage: boolean,
  showReview: boolean,
  onCloseReview: () => void,
  onClosePage: () => void,
): void {
  if (event.defaultPrevented || event.key !== "Escape") return;
  const action = classifyLayoutEscape(event.target as Element, showSessionsPage, showReview);
  if (action === "none") return;
  event.preventDefault();
  event.stopPropagation();
  if (action === "close-review") onCloseReview();
  else onClosePage();
}

function handleShellSessionsTabKeyDown(
  event: ReactKeyboardEvent<HTMLElement>,
  rootRef: RefObject<HTMLDivElement | null>,
): void {
  if (event.defaultPrevented || event.key !== "Tab" || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
  const resume = findResumeButtonForSessionsTab(event.target, event.currentTarget, rootRef.current, ENABLED_RESUME_BUTTON);
  if (!resume) return;
  const target = resume.closest("[hidden]") ? rootRef.current?.querySelector<HTMLButtonElement>("[data-toolbar-more]") : resume;
  target?.focus();
  if (document.activeElement === target) event.preventDefault();
}

function resolveJumpShortcutLabel(shortcut: string | null | undefined) {
  if (!shortcut) return undefined;
  const platform = typeof window === "undefined" ? undefined : window.orkworks?.platform;
  return formatHotkeyLabel(shortcut, platform);
}

function buildShellActionsModel(
  sourcesReady: boolean,
  sessions: ShellSessionsProps,
  recommendationSource: ReturnType<typeof useActionsRecommendations>,
) {
  return buildActionsOverview(
    sourcesReady ? sessions.items : [],
    sourcesReady ? sessions.sourceStatus ?? "loading" : "unavailable",
    recommendationSource.items,
    recommendationSource.status,
  );
}

function ShellTerminalRegion(props: Readonly<{
  workspace: ShellWorkspaceProps;
  sessions: ShellSessionsProps;
  review: ShellReviewProps;
  session: SessionInfo | null;
  sourcesReady: boolean;
  bannerAction: ReturnType<typeof useAutoArchiveBannerAction>;
  documentInvokerSessionId: RefObject<string | null>;
}>) {
  const { workspace, sessions, review, session, sourcesReady, bannerAction, documentInvokerSessionId } = props;
  const source = session && sourcesReady && sessions.sourceStatus === "ready"
    ? recoverySource(session, sessions.items) : undefined;
  const reviewSource = sessions.onContinueInFreshSession;
  const autoArchiveWarning = resolveAutoArchiveWarning(session);
  const workspaceIdentity = workspace.isSwitching ? null : (workspace.info?.workspaceIdentity ?? workspace.info?.path ?? null);
  const recordWarmSwitch = useMemo(createWarmSwitchTracker, [workspace.generation, workspaceIdentity]);
  return <section className="shell-region shell-region--central" aria-label="Terminal" data-shell-region="terminal">
    {session && autoArchiveWarning && <AutoArchiveWarningBanner key={autoArchiveWarning.scheduledAt} scheduledAt={autoArchiveWarning.scheduledAt} variant="terminal"
      disabled={!sourcesReady || !sessions.onAction || !session.sessionActionToken || bannerAction.isPending(session.id)}
      onKeep={() => bannerAction.runAction(session.id, session.sessionActionToken, "favorite", "Could not favorite session.")}
      onArchiveNow={() => bannerAction.runAction(session.id, session.sessionActionToken, "archive", "Could not archive session.")} />}
    <TerminalPanel key={`${session?.id ?? "none"}-${sessions.resumeTick}`} backendStatus={workspace.backendStatus} session={session}
      recordWarmSwitch={recordWarmSwitch}
      workspaceIdentity={workspaceIdentity}
      onReviewSource={source && reviewSource ? () => reviewSource(source) : undefined}
      onBackendUnavailable={workspace.onBackendUnavailable} onRetryBackend={workspace.onRetryBackend} onSelectPlan={(id, path) => {
        documentInvokerSessionId.current = null;
        return review.onSelectPlan?.(id, path) ?? Promise.reject(new Error("Document selection is unavailable."));
      }} />
  </section>;
}

function ShellInspectorHost(props: Readonly<{
  layout: ReturnType<typeof computeShellLayout>;
  inspector: InspectorDestination | null;
  previewTarget: PreviewState["target"];
  workspaceInfo: WorkspaceInfo | null;
  hasComposer: boolean;
  reviewing: boolean;
  preferences: ShellPreferencesProps;
  utilityContent: ReactNode;
  onRunCommand: (command: ShellCommand, reveal?: boolean) => void;
  onTogglePin: () => void;
  onClose: () => void;
}>) {
  const { layout, inspector, previewTarget, workspaceInfo, hasComposer, reviewing, preferences, utilityContent, onRunCommand, onTogglePin, onClose } = props;
  return <div className={layout.inspectorOverlay ? "shell-inspector-host shell-inspector-host--overlay" : "shell-inspector-host"}
    style={layout.inspectorOverlay ? { width: layout.inspectorWidth + 6 } : undefined}>
    <RegionSeparator label="Inspector" direction={-1} minimum={280} maximum={layout.inspectorMaximum} value={layout.inspectorWidth}
      onChange={value => preferences.onChange({ ...preferences.value, inspectorWidth: value })} />
    <aside className="shell-region shell-region--inspector" aria-label="Contextual inspector" data-shell-region="inspector" tabIndex={-1}>
      <ShellUtilityHeader temporary={false} inspector={inspector} previewTarget={previewTarget} workspaceInfo={workspaceInfo}
        hasComposer={hasComposer} reviewing={reviewing} inspectorPinned={preferences.value.inspectorPinned}
        onRunCommand={onRunCommand} onTogglePin={onTogglePin} onClose={onClose} />
      {utilityContent}
    </aside>
  </div>;
}

export default function ApplicationShell(props: Readonly<Props>) {
  const { workspace, sessions, navigation, review, preview, composer, recommendations, preferences } = props;
  const { backendStatus, generation: workspaceGeneration, isSwitching: isSwitchingWorkspace } = workspace;
  const { inspector, centralSurface, focusTarget } = navigation;
  const controller = navigation.controller;
  const { jumpToSessionShortcut } = preferences;
  const jumpShortcutLabel = resolveJumpShortcutLabel(jumpToSessionShortcut);

  const rootRef = useRef<HTMLDivElement>(null);
  const navigationMenuRef = useRef<HTMLDetailsElement>(null);
  const navigationPopoverRef = useRef<HTMLDivElement>(null);
  const [navigationMenuOpen, setNavigationMenuOpen] = useState(false);
  const [sessionFilter, setSessionFilter] = useState<SessionListFilter>("all");
  const invokerRef = useRef<HTMLElement | null>(null);
  const invokerSelectorRef = useRef<string | null>(null);
  const reviewInvoker = useRef<{ element: HTMLElement | null; selector: string | null } | null>(null);
  const documentInvokerSessionId = useRef<string | null>(null);
  const previewReadingPosition = useRef<PreviewReadingPosition | null>(null);
  useEffect(() => { previewReadingPosition.current = null; }, [workspaceGeneration, sessions.activeId]);
  const creationReturn = useRef<{ inspector: InspectorDestination | null; sessionsPage: boolean } | null>(null);
  const workspaceGenerationRef = useRef(workspaceGeneration);
  workspaceGenerationRef.current = workspaceGeneration;
  const focusIntent = useRef<ShellFocusIntent | null>(null);
  const width = useShellElementWidth(rootRef);
  const [sessionsPage, setSessionsPage] = useState(false);
  const [toolbarResumeWarningOpen, setToolbarResumeWarningOpen] = useState(false);
  const [detailsResumeWarningOpen, setDetailsResumeWarningOpen] = useState(false);
  const [focusTick, setFocusTick] = useState(0);
  const [actionFocusRequest, setActionFocusRequest] = useState<{ scope: string; sequence: number }>({ scope: "", sequence: 0 });
  const [actionInspection, setActionInspection] = useState<{ scope: string; row: ActionRow | null }>({ scope: "", row: null });

  const jumpWorkspaceKey = workspace.info?.workspaceIdentity || workspace.info?.path || "";
  const actionsScope = `${jumpWorkspaceKey}:${workspaceGeneration}`;
  const sourcesReady = Boolean(workspace.info) && !isSwitchingWorkspace && backendStatus === "connected";
  const recommendationSource = useActionsRecommendations(actionsScope, sourcesReady && recommendations.taskmasterReady, workspace.info?.workspaceIdentity ?? "");
  const actionsModel = useMemo(
    () => buildShellActionsModel(sourcesReady, sessions, recommendationSource),
    [sourcesReady, sessions.items, sessions.sourceStatus, recommendationSource.items, recommendationSource.status],
  );
  const session = sessions.items.find(s => s.id === sessions.activeId) ?? null;
  const view = deriveShellVisibility({
    width, preferences: preferences.value, inspector, sessionsPage, hasComposer: Boolean(composer.content),
    centralSurface, activeSessionId: sessions.activeId, reviewError: review.error,
    session, resumingIds: sessions.resumingIds, backendStatus, isSwitchingWorkspace,
  });
  const {
    recommendationsPage, skillsPage, changesPage, centralUtility, layout, compact,
    showSessionsPage, temporaryUtility, showComposer, reviewing, showReview, showTerminal,
    showSessions, showInspector, showRail, columns, isResuming, canResume,
  } = view;
  const recommendationExpansion = useRecommendationExpansion(actionsScope, recommendationsPage, recommendations.onOpen);
  useCompactPopover(compact && !showSessions && navigationMenuOpen, navigationMenuRef, navigationPopoverRef, "start");
  useEffect(() => setNavigationMenuOpen(false), [workspaceGeneration, showSessions]);
  const roundTrip = useShellRoundTrip(workspaceGeneration, session);
  const bannerAction = useAutoArchiveBannerAction(sessions.onAction);

  const { beginNavigation, isNavigationCurrent } = useNavigationIntent(controller, workspaceGenerationRef);
  const requestFocus = (intent: ShellFocusIntent) => { focusIntent.current = intent; setFocusTick(tick => tick + 1); };
  const selectSession = useCallback((id: string) => {
    creationReturn.current = null;
    roundTrip.endRoundTrip();
    sessions.onSelect(id);
  }, [sessions.onSelect, roundTrip.endRoundTrip]);

  const [pagedAllSessionsRequest, setPagedAllSessionsRequest] = useState<{
    workspaceGeneration: number;
    sequence: number;
    query: string;
  } | null>(null);
  const pagedAllSessionsSequenceRef = useRef(0);
  const commandRef = useRef<(command: ShellCommand, reveal?: boolean, toggleSessions?: boolean, directRoundTrip?: boolean) => void>(() => {});
  const jump = useShellJumpPicker({
    workspaceGeneration, jumpWorkspaceKey, isSwitchingWorkspace, hasWorkspace: Boolean(workspace.info),
    sessions: sessions.items, activeSessionId: sessions.activeId, rootRef,
    onSelectSession: selectSession, onFocusTerminalCommand: () => commandRef.current("terminal"),
  });

  const commandCtx: ShellCommandContext = {
    props, rootRef, invokerRef, invokerSelectorRef, reviewInvoker, documentInvokerSessionId, previewReadingPosition,
    creationReturn, session, actionsScope, layout, compact, sessionsPage, showSessionsPage, showComposer,
    temporaryUtility, reviewing, showReview, changesPage, canResume, isResuming, sourcesReady,
    jumpOpen: jump.isOpen, openJump: jump.openJump, clearJump: jump.clearJump, selectSession,
    endRoundTrip: roundTrip.endRoundTrip, enterReviewRoundTrip: roundTrip.enterReview, enterChangesRoundTrip: roundTrip.enterChanges,
    setSessionsPage, setActionFocusRequest, beginNavigation, isNavigationCurrent, requestFocus,
  };
  const runCommand = (command: ShellCommand, reveal = false, toggleSessions = false, directRoundTrip = true) =>
    dispatchShellCommand(commandCtx, command, reveal, toggleSessions, directRoundTrip);
  commandRef.current = runCommand;
  const closePage = () => closeShellPage(commandCtx);
  const closeReviewPage = () => closeShellReviewPage(commandCtx);
  const activateSelectedSession = (visibleSessionId?: string) => activateShellSession(commandCtx, visibleSessionId);

  useSessionAttentionAlerts({
    scope: sourcesReady && sessions.sourceStatus === "ready" ? actionsScope : null,
    sessions: sessions.items,
    visibleSessionId: showTerminal ? sessions.activeId : null,
    dialogOpen: sessions.alertNavigationBlocked === true || toolbarResumeWarningOpen || detailsResumeWarningOpen,
    desktopEnabled: preferences.desktopSessionNotifications === true,
    openSession: id => { selectSession(id); commandRef.current("terminal"); },
  });
  useLayoutEffect(() => {
    const dispatch: ShellCommandHandler = (command, reveal = false) => commandRef.current(command, reveal);
    return controller ? controller.registerCommandHandler(dispatch) : navigation.onRegisterCommand?.(dispatch);
  }, [controller, navigation.onRegisterCommand]);
  useEffect(() => {
    jump.clearJump();
    setPagedAllSessionsRequest(null);
    setSessionFilter("all");
    setSessionsPage(false);
    creationReturn.current = null;
    invokerRef.current = null;
    invokerSelectorRef.current = null;
    reviewInvoker.current = null;
    roundTrip.endRoundTrip();
  }, [workspaceGeneration, roundTrip.endRoundTrip, jump.clearJump]);

  useUnpinnedInspectorDismiss({
    showInspector, inspector, inspectorPinned: preferences.value.inspectorPinned, rootRef, beginNavigation,
    onInspect: navigation.onInspect, controller,
  });
  useShellFocusEffects({
    rootRef, focusIntent, invokerRef, invokerSelectorRef, focusTick, showComposer, showTerminal,
    showSessionsPage, temporaryUtility, showInspector, reviewing, reviewError: review.error, inspector,
    previewActivation: preview.state.activation, workspaceGeneration, activeSessionId: session?.id,
    focusTarget, onFocusTerminal: sessions.onFocusTerminal,
  });
  useShellLifecycleEffects(backendStatus, { showSessions, showTerminal, showInspector, temporaryUtility, inspector, showReview });

  const showRecommendations = shouldShowRecommendationsPanel(Boolean(workspace.info));
  const workspaceNavigation = <>
    <div className="shell-sidebar-heading">
      <div className="shell-workspace">{workspace.control}</div>
      {showSessions && !compact && <button type="button" data-shell-command="sessions" data-shell-collapse aria-label="Collapse sidebar" title="Collapse sidebar" aria-expanded={true} onClick={() => runCommand("sessions", false, true)}><PanelLeft size={16} aria-hidden="true" /></button>}
    </div>
    <nav className="shell-sidebar-navigation" aria-label="Workspace navigation">
      {showSessionsPage && <p className="shell-actions-counts" title={`${actionsModel.sessionCountLabel}; ${actionsModel.recommendationCountLabel}`}>
        <span className="sr-only">{actionsModel.sessionCountLabel} · {actionsModel.recommendationCountLabel}</span>
        <span data-actions-counts aria-hidden="true">
          <ToolbarCount source="sessions" value={actionsModel.sessionCountValue} />
          <ToolbarCount source="recommendations" value={actionsModel.recommendationCountValue} />
        </span>
      </p>}
      <ShellNavigationButtons hasWorkspace={Boolean(workspace.info)} showRecommendations={showRecommendations} inspector={inspector} skillsPage={skillsPage} onCreate={composer.onCreate} onRunCommand={runCommand} />
    </nav>
  </>;
  const settingsAndStatus = <>
    <button type="button" data-shell-settings onClick={() => preferences.onOpenSettings()}><Settings size={16} aria-hidden="true" />Settings</button>
    {backendStatus !== "picker" && <span className={`shell-connection ${backendStatus === "connected" ? "ok" : "warn"}`}><span aria-hidden="true" />{backendStatus}</span>}
  </>;
  // A SQLite workspace lists running sessions, plus the past one that is open.
  const isPaged = workspace.info?.sessionReadProtocol === 2;
  const openPagedAllSessions = (query: string) => {
    beginNavigation();
    jump.closeJump(false);
    if (!showSessions) {
      if (compact) {
        setSessionsPage(true);
        navigation.onInspect(null);
      } else {
        preferences.onChange({ ...preferences.value, sessionsVisible: true });
      }
    }
    const sequence = ++pagedAllSessionsSequenceRef.current;
    setPagedAllSessionsRequest({
      workspaceGeneration,
      sequence,
      query,
    });
  };
  const consumePagedOpenAllRequest = useCallback((sequence: number) => {
    setPagedAllSessionsRequest(previous => previous?.sequence === sequence ? null : previous);
  }, []);
  const pagedOpenAllRequest = pagedAllSessionsRequest?.workspaceGeneration === workspaceGeneration
    ? { sequence: pagedAllSessionsRequest.sequence, query: pagedAllSessionsRequest.query }
    : null;
  const knownSessionIds = resolveKnownSessionIds(sourcesReady, sessions.sourceStatus, sessions.items, isPaged);
  const utilityContent = <ShellUtilityContent shell={props} session={session} knownSessionIds={knownSessionIds}
    actionsScope={actionsScope} actionsModel={actionsModel} actionFocusRequest={actionFocusRequest} actionInspection={actionInspection}
    recommendationSource={recommendationSource} recommendationExpansion={recommendationExpansion} previewReadingPosition={previewReadingPosition}
    roundTrip={roundTrip}
    onOpenPreviewReview={() => {
      captureCommandInvoker(commandCtx, "review");
      reviewInvoker.current = { element: invokerRef.current, selector: invokerSelectorRef.current };
      void preview.onOpenReview().catch(() => pushToast("error", "This document is no longer available for Review."));
    }}
    onDetailsResumeWarningOpenChange={setDetailsResumeWarningOpen}
    onReviewChanges={() => runCommand("changes", true, false, false)}
    onReviewPlan={kind => openDetailsPlanReview(commandCtx, kind)}
    onPreviewPlan={kind => openDetailsPlanPreview(commandCtx, kind)}
    onInspectAction={row => setActionInspection({ scope: actionsScope, row })}
    onActionFocusHandled={() => setActionFocusRequest(old => ({ ...old, scope: "" }))}
    onOpenActionSession={id => openActionSession(commandCtx, id)} />;
  const listedSessions = useMemo(() => isPaged ? sessions.items.filter(item => !isHistoricalSession(item)) : sessions.items, [isPaged, sessions.items]);
  const sessionList = <SessionListPanel onAttentionUpdated={sessions.onTitleUpdated} workspaceGeneration={workspaceGeneration} workspace={workspace.info} sessions={listedSessions} runningOnly={isPaged} activeSessionId={sessions.activeId}
    sourceStatus={sourcesReady ? sessions.sourceStatus ?? "loading" : "unavailable"}
    unreadIds={sessions.unreadIds} acknowledgedIds={sessions.acknowledgedIds} harnesses={sessions.harnesses}
    onSelectSession={selectSession} filter={sessionFilter} onFilterChange={setSessionFilter} resumingSessionIds={sessions.resumingIds}
    actionsEnabled={backendStatus === "connected" && !isSwitchingWorkspace} onSessionAction={sessions.onAction}
    onResumeSession={sessions.onRowResume ?? sessions.onResume} onActivateSession={activateSelectedSession} onOpenWorkspace={workspace.onOpen} />;
  const reviewTitle = "Review — " + (session?.label || "Selected session");
  const toggleInspectorPin = () => preferences.onChange({ ...preferences.value, inspectorPinned: !preferences.value.inspectorPinned });

  return <div ref={rootRef} className="shell-layout" inert={props.inert} data-mode={layout.mode} data-density={preferences.value.density}
    onKeyDown={event => handleShellLayoutKeyDown(event, showSessionsPage, showReview, closeReviewPage, closePage)}>
    <div className="shell-grid" style={{ gridTemplateColumns: compact ? "minmax(0, 1fr)" : columns.join(" ") }}>
      {showRail && <ShellSidebarRail backendStatus={backendStatus}
        navigationButtons={<ShellNavigationButtons hasWorkspace={Boolean(workspace.info)} showRecommendations={showRecommendations} inspector={inspector} skillsPage={skillsPage} iconOnly onCreate={composer.onCreate} onRunCommand={runCommand} />}
        onExpandSessions={() => runCommand("sessions", false, true)} onOpenSettings={() => preferences.onOpenSettings()} />}
      {showSessions && <section className="shell-region shell-region--sessions" aria-label="Sessions region" data-shell-region="sessions"
        onKeyDown={event => handleShellSessionsTabKeyDown(event, rootRef)}>
        <div className="shell-sidebar-top">{workspaceNavigation}</div>
        <header className="shell-region-header shell-sessions-header"><h2 data-shell-sessions-heading tabIndex={-1}>Sessions</h2>
          <button type="button" data-shell-command="jump-to-session"
            title={jumpShortcutLabel ? `Jump to Session (${jumpShortcutLabel.visible})` : "Jump to Session"}
            aria-label="Jump to Session" aria-description={jumpShortcutLabel?.spoken} onClick={jump.openJump}>
            <Search size={16} aria-hidden="true" /><span>Jump to Session</span>
          </button>
          {showSessionsPage && <button type="button" data-shell-command="sessions" data-shell-return onClick={closePage}>{reviewing ? "Back to Review" : "Back to Terminal"}</button>}
        </header>
        {isPaged && workspace.info
          ? <PagedWorkspaceSessions key={workspaceGeneration} workspaceIdentity={workspace.info.workspaceIdentity} activeSessionId={sessions.activeId}
            actionsEnabled={backendStatus === "connected" && !isSwitchingWorkspace} openAllRequest={pagedOpenAllRequest}
            onConsumeOpenAllRequest={consumePagedOpenAllRequest}
            onOpenSession={selectSession} onSessionAction={sessions.onAction} onResumeSession={id => sessions.onResume(id, "exact")}>
            {sessionList}
          </PagedWorkspaceSessions>
          : sessionList}
        <footer className="shell-sidebar-footer">{settingsAndStatus}</footer>
      </section>}
      {layout.sessionsVisible && <RegionSeparator label="Sessions" minimum={200} maximum={layout.sessionsMaximum} value={layout.sessionsWidth}
        onChange={value => preferences.onChange({ ...preferences.value, sessionsWidth: value })} />}
      {(!showSessionsPage || !!composer.content) && <main className="shell-main" hidden={showSessionsPage}>
        <nav className={recommendationsPage ? "shell-toolbar shell-toolbar--recommendations" : "shell-toolbar"} aria-label="Content navigation">
          {compact && <button type="button" data-shell-command="sessions" aria-label="Sessions" title="Sessions" aria-expanded={showSessions} onClick={() => runCommand("sessions", false, true)}><PanelLeft size={17} aria-hidden="true" /></button>}
          {!showSessions && <ShellNavigationMenu workspaceGeneration={workspaceGeneration} menuRef={navigationMenuRef} popoverRef={navigationPopoverRef}
            workspaceNavigation={workspaceNavigation} settingsAndStatus={settingsAndStatus} onToggleOpen={setNavigationMenuOpen} />}
          <ToolbarCommands context={recommendationsPage
            ? <RecommendationsContext path={workspace.info?.path} onClose={closePage}
                returnLabel={resolveUtilityReturnLabel(Boolean(workspace.info), Boolean(composer.content), reviewing)} />
            : <ShellToolbarContext showComposer={showComposer} skillsPage={skillsPage}
                temporaryUtility={temporaryUtility} inspector={inspector} showReview={showReview} session={session} harnesses={sessions.harnesses} />}>
            <ShellSessionControls shell={props} showComposer={showComposer} showTerminal={showTerminal} sourcesReady={sourcesReady} compact
              actionsScope={actionsScope} session={session} canResume={canResume} isResuming={isResuming} reviewing={reviewing} changesPage={changesPage}
              onResumeWarningOpenChange={setToolbarResumeWarningOpen} onRunCommand={runCommand} />
          </ToolbarCommands>
          <div className="shell-context-controls">
            <div className="shell-actions-controls" role="group" aria-label="Workspace actions">
              <button type="button" data-shell-command="actions"
                title={`Actions - ${actionsModel.sessionCountLabel}; ${actionsModel.recommendationCountLabel}`}
                aria-description={`${actionsModel.sessionCountLabel}; ${actionsModel.recommendationCountLabel}`}
                aria-expanded={inspector === "actions"} onClick={() => runCommand("actions")}>
                <span>Actions</span>
                <span data-actions-counts aria-hidden="true">
                  <ToolbarCount source="sessions" value={actionsModel.sessionCountValue} />
                  <ToolbarCount source="recommendations" value={actionsModel.recommendationCountValue} />
                </span>
              </button>
              <button type="button" data-shell-command="next-action" aria-label="Show next action" title="Show next action" onClick={() => runCommand("next-action")}><ArrowRight size={17} aria-hidden="true" /></button>
            </div>
            <button type="button" data-shell-command="details" aria-label="Details" title="Details" aria-expanded={inspector === "details"} onClick={() => runCommand("details")}><PanelRight size={17} aria-hidden="true" /></button>
          </div>
        </nav>
        {composer.content && <section hidden={!showComposer} className="shell-region shell-region--central shell-composer-region" aria-label="New agent session" data-shell-region="new-session">{composer.content}</section>}
        {showTerminal && <ShellTerminalRegion workspace={workspace} sessions={sessions} review={review} session={session}
          sourcesReady={sourcesReady} bannerAction={bannerAction} documentInvokerSessionId={documentInvokerSessionId} />}
        {showReview && <section className="shell-region shell-region--central" aria-label="Review" data-shell-region="review">
          <header className="shell-region-header">
            <h2 data-shell-review-heading tabIndex={-1} title={reviewTitle}>{reviewTitle}</h2>
            <button type="button" data-review-return onClick={closeReviewPage}>Back to Terminal</button>
          </header>
          <ReviewRoundTripContext.Provider value={roundTrip.reviewBridge}>{review.content}</ReviewRoundTripContext.Provider>
        </section>}
        {temporaryUtility && <section className="shell-region shell-region--central" aria-label={centralUtility && inspector ? SHELL_DESTINATION_TITLES[inspector] : "Temporary content page"} data-shell-region="utility">
          {!centralUtility && <ShellUtilityHeader temporary inspector={inspector} previewTarget={preview.state.target} workspaceInfo={workspace.info}
            hasComposer={Boolean(composer.content)} reviewing={reviewing} inspectorPinned={preferences.value.inspectorPinned}
            onRunCommand={runCommand} onTogglePin={toggleInspectorPin} onClose={closePage} />}
          {utilityContent}
        </section>}
      </main>}
      {showInspector && <ShellInspectorHost layout={layout} inspector={inspector} previewTarget={preview.state.target}
        workspaceInfo={workspace.info} hasComposer={Boolean(composer.content)} reviewing={reviewing}
        preferences={preferences} utilityContent={utilityContent}
        onRunCommand={runCommand} onTogglePin={toggleInspectorPin} onClose={closePage} />}
    </div>
    {jump.visible && <SessionJumpPicker sessions={orderedAllLoadedSessions(sessions.items)} recentIds={jump.recentIds}
      harnesses={sessions.harnesses} shortcut={jumpToSessionShortcut === null ? null : jumpShortcutLabel}
      sourceStatus={sessions.sourceStatus} runningOnly={isPaged}
      onOpenAllSessions={isPaged ? openPagedAllSessions : undefined}
      onPick={jump.pickJump} onClose={() => jump.closeJump(true)} />}
  </div>;
}
