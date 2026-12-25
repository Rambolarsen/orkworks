import type { PlanDocumentKind, SessionInfo } from "./api";
import type { CentralSurface, InspectorDestination, PreviewState } from "./shellNavigation";
import type { ShellPreferences } from "./orkworksWindow";
import type { ActionsSourceStatus } from "./actionsOverview";
import { computeShellLayout } from "./fixedShellLayout";
import { resumeChoices } from "./labels";

export const SHELL_DESTINATION_TITLES: Record<InspectorDestination, string> = {
  changes: "Changes",
  actions: "Actions",
  details: "Details",
  document: "Document",
  recommendations: "Recommendations",
  skills: "Skills",
};

const PREVIEW_KIND_LABELS: Record<PlanDocumentKind, string> = {
  design: "Design",
  implementation: "Plan",
};

const FALLBACK_FOCUS_SELECTORS = [
  "[data-shell-page-heading]",
  "[data-shell-review-heading]",
  "[data-shell-terminal-focus]",
  "[data-shell-sessions-heading]",
] as const;

const TERMINAL_HEADING_SELECTORS = [
  "[data-shell-command=details]",
  ".shell-toolbar button",
  ".shell-sidebar-navigation button",
] as const;

export function resolveUtilityHeading(
  inspector: InspectorDestination | null,
  previewTarget: PreviewState["target"],
): string {
  if (inspector === "document" && previewTarget) {
    const kindLabel = PREVIEW_KIND_LABELS[previewTarget.kind] ?? "Document";
    return `${kindLabel}: ${previewTarget.title}`;
  }
  return inspector ? SHELL_DESTINATION_TITLES[inspector] : "Details";
}

export function resolveUtilityReturnLabel(
  hasWorkspace: boolean,
  hasComposer: boolean,
  reviewing: boolean,
): string {
  if (!hasWorkspace) return "Back to workspaces";
  if (hasComposer) return "Back to New session";
  return reviewing ? "Back to Review" : "Back to Terminal";
}

export function resolveToolbarTitle(
  showComposer: boolean,
  skillsPage: boolean,
  recommendationsPage: boolean,
  sessionLabel?: string,
): string {
  if (showComposer) return "New agent session";
  if (skillsPage) return "Skills";
  if (recommendationsPage) return "Recommendations";
  return sessionLabel || "Terminal";
}

export function resolveToolbarSurface(
  temporaryUtility: boolean,
  inspector: InspectorDestination | null,
  showReview: boolean,
): string {
  if (temporaryUtility && inspector) return SHELL_DESTINATION_TITLES[inspector];
  return showReview ? "Review" : "Terminal";
}

export function resolveToolbarStaticSubtitle(
  showComposer: boolean,
  skillsPage: boolean,
  recommendationsPage: boolean,
): string | null {
  if (showComposer) return "Start a session in this workspace";
  if (skillsPage) return "Workspace and personal skills";
  if (recommendationsPage) return "Workspace recommendations";
  return null;
}

export function resolveInvokerSelector(invoker: HTMLElement | null): string | null {
  if (!invoker) return null;
  if (invoker.closest(".shell-navigation-menu")) return ".shell-navigation-menu summary";
  const command = invoker.dataset.shellCommand;
  return command ? `[data-shell-command="${command}"]` : null;
}

export function resolveClosePageFocusIntent(
  inspector: InspectorDestination | null,
  changesPage: boolean,
  matchesDocumentInvoker: boolean,
): "document-return" | "terminal-heading" | "terminal" | "return" {
  if (inspector === "document") {
    return matchesDocumentInvoker ? "document-return" : "terminal-heading";
  }
  return changesPage ? "terminal" : "return";
}

export function focusFirstMatching(root: HTMLElement, selectors: readonly string[]): boolean {
  for (const selector of selectors) {
    const element = root.querySelector<HTMLElement>(selector);
    if (element) {
      element.focus({ preventScroll: true });
      return true;
    }
  }
  return false;
}

export function focusShellFallback(root: HTMLElement): void {
  focusFirstMatching(root, FALLBACK_FOCUS_SELECTORS);
}

export function focusTerminalHeadingFallback(root: HTMLElement): void {
  focusFirstMatching(root, TERMINAL_HEADING_SELECTORS);
}

export function focusSessionsRegion(root: HTMLElement): void {
  const list = document.getElementById("sessions-list");
  if (list) {
    list.focus({ preventScroll: true });
    return;
  }
  root.querySelector<HTMLElement>("[data-shell-sessions-heading]")?.focus({ preventScroll: true });
}

export function resolveReturnTarget(
  root: HTMLElement,
  invoker: HTMLElement | null,
  selector: string | null,
): HTMLElement | null {
  let target: HTMLElement | null = null;
  if (invoker?.isConnected && !invoker.closest("details:not([open])") && invoker.getClientRects().length > 0) {
    target = invoker;
  } else if (selector) {
    target = root.querySelector<HTMLElement>(selector);
  }
  const closedDisclosure = target?.closest("details:not([open])");
  if (closedDisclosure) return closedDisclosure.querySelector<HTMLElement>("summary");
  return target;
}

export function isToolbarControlCoveredByOverlay(
  root: HTMLElement | null,
  control: Element | null,
  previous: Element | null,
): boolean {
  if (!control || control === previous || !root?.querySelector(".shell-toolbar")?.contains(control)) {
    return false;
  }
  const overlay = root.querySelector(".shell-inspector-host--overlay");
  if (!overlay) return false;
  const target = control.getBoundingClientRect();
  const panel = overlay.getBoundingClientRect();
  return target.right > panel.left
    && target.left < panel.right
    && target.bottom > panel.top
    && target.top < panel.bottom;
}

export function classifyLayoutEscape(
  target: Element,
  showSessionsPage: boolean,
  showReview: boolean,
): "none" | "close-page" | "close-review" {
  if (target.closest("[role=dialog]")) return "none";
  if (target.closest(".shell-inspector-host, [data-shell-region=utility]")) return "close-page";
  if (!showSessionsPage && !showReview) return "none";
  // This handler owns document/temporary-page return, never terminal input or modal Escape.
  if (target.closest("[data-shell-region=terminal], .shell-navigation-menu")) return "none";
  if (target.closest(".workspace-history-dropdown")?.querySelector(".workspace-history-panel")) return "none";
  if (showReview && !target.closest("[data-shell-region=review], .shell-toolbar")) return "none";
  return showReview ? "close-review" : "close-page";
}

export function findResumeButtonForSessionsTab(
  eventTarget: EventTarget | null,
  region: HTMLElement,
  root: HTMLElement | null,
  enabledResumeSelector: string,
): HTMLButtonElement | null {
  if (!(eventTarget instanceof HTMLElement)) return null;
  const fromList = eventTarget.id === "sessions-list"
    || (eventTarget.closest(".session-context-menu") !== null && document.activeElement?.id === "sessions-list");
  if (!fromList || !region.querySelector('#sessions-list [data-selected="true"]')) return null;
  return root?.querySelector<HTMLButtonElement>(enabledResumeSelector) ?? null;
}

export function deriveShellColumns(
  showRail: boolean,
  layout: ReturnType<typeof computeShellLayout>,
  showInspector: boolean,
): string[] {
  const columns: string[] = [];
  if (showRail) columns.push("52px");
  if (layout.sessionsVisible) columns.push(`${layout.sessionsWidth}px`, "6px");
  columns.push("minmax(0, 1fr)");
  if (showInspector && !layout.inspectorOverlay) columns.push("6px", `${layout.inspectorWidth}px`);
  return columns;
}

export function canResumeSession(
  session: SessionInfo | null,
  backendStatus: string,
  isSwitchingWorkspace: boolean,
): boolean {
  if (session?.lifecycle !== "dead" || session.sessionState === "archived") return false;
  if (session.managedWorktree?.cleanupStatus === "removed") return false;
  if (backendStatus !== "connected" || isSwitchingWorkspace) return false;
  return resumeChoices(session).some(option => !option.unavailable);
}

export function deriveShellVisibility(input: {
  width: number;
  preferences: ShellPreferences;
  inspector: InspectorDestination | null;
  sessionsPage: boolean;
  hasComposer: boolean;
  centralSurface: CentralSurface | undefined;
  activeSessionId: string | null;
  reviewError: boolean | undefined;
  session: SessionInfo | null;
  resumingIds: ReadonlySet<string> | undefined;
  backendStatus: string;
  isSwitchingWorkspace: boolean;
}) {
  const { width, preferences, inspector, sessionsPage, hasComposer, centralSurface, activeSessionId, reviewError, session, resumingIds, backendStatus, isSwitchingWorkspace } = input;
  const recommendationsPage = inspector === "recommendations";
  const skillsPage = inspector === "skills";
  const changesPage = inspector === "changes";
  const centralUtility = recommendationsPage || skillsPage || changesPage;
  const layout = computeShellLayout(width, preferences, inspector !== null && !centralUtility);
  const compact = layout.mode === "compact";
  const showSessionsPage = compact && sessionsPage;
  const temporaryUtility = !showSessionsPage && inspector !== null && (layout.inspectorPage || centralUtility);
  const showComposer = hasComposer && !showSessionsPage && !temporaryUtility;
  const reviewSurfaceActive = centralSurface?.kind === "review" && centralSurface.sessionId === activeSessionId;
  const reviewing = reviewSurfaceActive || (Boolean(reviewError) && Boolean(activeSessionId));
  const showReview = reviewing && !showSessionsPage && !temporaryUtility && !showComposer;
  const showTerminal = !showSessionsPage && !temporaryUtility && !showComposer && !reviewing;
  const showSessions = showSessionsPage || layout.sessionsVisible;
  const showInspector = !showSessionsPage && !centralUtility && layout.inspectorWidth > 0 && inspector !== null;
  const showRail = !compact && !layout.sessionsVisible;
  const columns = deriveShellColumns(showRail, layout, showInspector);
  const isResuming = Boolean(session && resumingIds?.has(session.id));
  const canResume = canResumeSession(session, backendStatus, isSwitchingWorkspace);
  return {
    recommendationsPage, skillsPage, changesPage, centralUtility, layout, compact,
    showSessionsPage, temporaryUtility, showComposer, reviewing, showReview, showTerminal,
    showSessions, showInspector, showRail, columns, isResuming, canResume,
  };
}

export type KnownSessionIds = Pick<ReadonlySet<string>, "has">;

export function resolveKnownSessionIds(
  sourcesReady: boolean,
  sourceStatus: ActionsSourceStatus | undefined,
  sessions: readonly SessionInfo[],
  isPaged = false,
): KnownSessionIds | undefined {
  if (!sourcesReady || (sourceStatus !== "ready" && sourceStatus !== "partial")) return undefined;
  // A SQLite workspace lists running sessions only. Whether another is still saved
  // is known when it is opened, which says so if it is gone.
  if (isPaged) return { has: () => true };
  return new Set(sessions.map(item => item.id));
}

export function resolveAutoArchiveWarning(session: SessionInfo | null) {
  if (session?.sessionState !== "active" || session.favorited) return undefined;
  return session.autoArchiveWarning;
}
