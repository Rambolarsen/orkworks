import type { AppearanceSettings, ResolvedAppearance } from "./appearance";
import type { RendererSettings } from "./settingsMemory";
import type { GitChangesRequest, GitChangesResult } from "./gitChangesTypes";
import type { SessionTrialCounts } from "./sessionTrialBridge";
import type { SessionTitleRequest, SessionTitleResult } from "./sessionTitle";
import type {
  SessionAttentionOverrideRequest,
  SessionAttentionOverrideResult,
} from "./sessionAttentionOverride";
import type { StartupBugReportDiagnostics } from "./startupBugReportContext";
import { contextBridge, ipcRenderer, webUtils } from "electron";
import { subscribeBackendLifecycle, type BackendLifecycleEvent, type BackendRetryResult, type InitialWorkspaceSnapshot } from "./backendLifecycleEvent";
import {
  canonicalizePagedSessionReadBinding,
  PAGED_SESSION_READ_FENCE_CHANNEL,
  PAGED_SESSION_READ_GET_BINDING_CHANNEL,
  subscribePagedSessionReadFence,
  type PagedSessionReadBindingSnapshot,
  type PagedSessionReadIpcEvent,
} from "./pagedSessionReadIpc";
import type { UpdateStatus } from "./updateService";
import type { PeonSelectionSaveResult } from "./providerTypes";
import type { PeonCaptureSaveResult, PeonCaptureTarget, PeonCaptureView } from "./peonCaptureIpc";

import type { ActiveHarnessSaveResult, GroupedIntegrationStatusResult } from "./activeHarnessIntegration";
import type { TaskmasterAcceptOptions } from "./taskmasterIpc";
import type { ShellLayoutSnapshot, ShellMemoryDiagnostic, ShellMemoryResult, ShellPreferences } from "./shellLayoutMemory";
import type { ShellMemoryRebuildResult } from "./shellMemoryRebuild";
import type { LastCentralSurface } from "./workspaceNavigationMemory";

type WorkspaceNavigationView = { lastCentralSurface: LastCentralSurface | null; revision: number; diagnostic: ShellMemoryDiagnostic | null };

const developmentUpdateStatus: UpdateStatus = {
  state: "unavailable",
  reason: "development",
  sequence: 0,
};

const packagedUpdater = process.argv.includes("--orkworks-packaged=true");

contextBridge.exposeInMainWorld("orkworks", {
  platform: process.platform,
  ...(!packagedUpdater && {
    startSessionTrial: (workspace: string, run: string): Promise<void> =>
      ipcRenderer.invoke("session-trial:start", workspace, run),
    stopSessionTrial: (run: string): Promise<void> => ipcRenderer.invoke("session-trial:stop", run),
    onSessionTrial: (callback: (run: string, counts: SessionTrialCounts | null) => void) => {
      const handler = (_event: Electron.IpcRendererEvent, run: string, counts: SessionTrialCounts | null) =>
        callback(run, counts);
      ipcRenderer.on("session-trial:counts", handler);
      return () => ipcRenderer.removeListener("session-trial:counts", handler);
    },
  }),
  getBackendUrl: (): Promise<string> => ipcRenderer.invoke("get-backend-url"),
  getBackendToken: (): string => ipcRenderer.sendSync("get-backend-token-sync"),
  createSessionWithImages: (baseUrl: string, options: unknown): Promise<unknown> => ipcRenderer.invoke("create-session-with-images", baseUrl, options),
  attachLiveSessionImages: (baseUrl: string, options: unknown): Promise<{ paths: string[] }> => ipcRenderer.invoke("attach-live-session-images", baseUrl, options),
  getPathForFile: (file: File): string => {
    try {
      return webUtils.getPathForFile(file) || "";
    } catch {
      return "";
    }
  },
  createManagedWorktreeSession: (baseUrl: string, options: unknown): Promise<unknown> => ipcRenderer.invoke("create-managed-worktree-session", baseUrl, options),
  removeManagedWorktree: (workspacePath: string, sessionId: string, token: string): Promise<unknown> => ipcRenderer.invoke("remove-managed-worktree", workspacePath, sessionId, token),
  retryBackend: (): Promise<BackendRetryResult> => ipcRenderer.invoke("retry-backend"),
  getUpdateStatus: (): Promise<UpdateStatus> => !packagedUpdater
    ? Promise.resolve(developmentUpdateStatus)
    : ipcRenderer.invoke("get-update-status"),
  checkForUpdates: (): Promise<UpdateStatus> => !packagedUpdater
    ? Promise.resolve(developmentUpdateStatus)
    : ipcRenderer.invoke("check-for-updates"),
  downloadUpdate: (): Promise<UpdateStatus> => !packagedUpdater
    ? Promise.resolve(developmentUpdateStatus)
    : ipcRenderer.invoke("download-update"),
  requestUpdateInstall: (): Promise<UpdateStatus> => !packagedUpdater
    ? Promise.resolve(developmentUpdateStatus)
    : ipcRenderer.invoke("request-update-install"),
  onUpdateStatus: (callback: (status: UpdateStatus) => void): (() => void) => {
    if (!packagedUpdater) {
      callback(developmentUpdateStatus);
      return () => undefined;
    }
    const handler = (_event: Electron.IpcRendererEvent, status: UpdateStatus) => callback(status);
    ipcRenderer.on("update-status", handler);
    ipcRenderer.send("subscribe-update-status");
    return () => ipcRenderer.removeListener("update-status", handler);
  },
  onBackendLifecycle: (callback: (event: BackendLifecycleEvent) => void) =>
    subscribeBackendLifecycle(
      (listener) => {
        const handler = (_event: Electron.IpcRendererEvent, data: unknown) => listener(data);
        ipcRenderer.on("orkworks:backend-lifecycle", handler);
        return () => ipcRenderer.removeListener("orkworks:backend-lifecycle", handler);
      },
      () => ipcRenderer.invoke("get-backend-lifecycle"),
      callback,
    ),
  pagedSessionRead: {
    getBinding: (): Promise<PagedSessionReadBindingSnapshot | null> =>
      ipcRenderer.invoke(PAGED_SESSION_READ_GET_BINDING_CHANNEL).then(canonicalizePagedSessionReadBinding),
    onFenceEvent: (callback: (event: PagedSessionReadIpcEvent) => void): (() => void) =>
      subscribePagedSessionReadFence(
        (listener) => {
          const handler = (_event: Electron.IpcRendererEvent, data: unknown) => listener(data);
          ipcRenderer.on(PAGED_SESSION_READ_FENCE_CHANNEL, handler);
          return () => ipcRenderer.removeListener(PAGED_SESSION_READ_FENCE_CHANNEL, handler);
        },
        () => ipcRenderer.invoke(PAGED_SESSION_READ_GET_BINDING_CHANNEL),
        callback,
      ),
  },
  getInitialWorkspace: (): Promise<InitialWorkspaceSnapshot> => ipcRenderer.invoke("get-initial-workspace"),
  openWorkspace: (): Promise<unknown> => ipcRenderer.invoke("open-workspace"),
  getWorkspaceHistory: (): Promise<unknown> => ipcRenderer.invoke("get-workspace-history"),
  pinWorkspacePath: (path: string): Promise<unknown> => ipcRenderer.invoke("pin-workspace-path", path),
  unpinWorkspacePath: (path: string): Promise<unknown> => ipcRenderer.invoke("unpin-workspace-path", path),
  forgetWorkspacePath: (path: string): Promise<unknown> => ipcRenderer.invoke("forget-workspace-path", path),
  openRememberedWorkspace: (path: string): Promise<unknown> => ipcRenderer.invoke("open-remembered-workspace", path),
  getLayout: (): Promise<string | null> => ipcRenderer.invoke("get-layout"),
  saveLayout: (json: string): Promise<void> => ipcRenderer.invoke("save-layout", json),
  getShellLayout: (): Promise<ShellLayoutSnapshot> => ipcRenderer.invoke("get-shell-layout"),
  saveShellLayout: (preferences: ShellPreferences): Promise<ShellMemoryResult> => ipcRenderer.invoke("save-shell-layout", preferences),
  resetShellLayout: (): Promise<ShellMemoryResult> => ipcRenderer.invoke("reset-shell-layout"),
  rebuildShellLayout: (): Promise<ShellMemoryRebuildResult> => ipcRenderer.invoke("rebuild-shell-layout"),
  workspaceInterest: (workspace: string, change?: { binding: string; interested: boolean }): Promise<{ binding: string; interested: boolean }> => ipcRenderer.invoke("workspace-interest", workspace, change),
  getWorkspaceNavigation: (): Promise<WorkspaceNavigationView> => ipcRenderer.invoke("get-workspace-navigation"),
  completeWorkspaceNavigation: (surface: LastCentralSurface): Promise<ShellMemoryResult> => ipcRenderer.invoke("complete-workspace-navigation", surface),
  deleteWorkspaceNavigation: (): Promise<ShellMemoryResult> => ipcRenderer.invoke("delete-workspace-navigation"),
  rebuildWorkspaceNavigation: (): Promise<ShellMemoryRebuildResult> => ipcRenderer.invoke("rebuild-workspace-navigation"),
  saveApmExecutable: (path: string): Promise<void> => ipcRenderer.invoke("save-apm-executable", path),
  getSkillInventory: (): Promise<import("./skillTypes").SkillInventory> => ipcRenderer.invoke("get-skill-inventory"),
  readSkillDetail: (id: string): Promise<string> => ipcRenderer.invoke("read-skill-detail", id),
  pickSkillSource: (): Promise<string | null> => ipcRenderer.invoke("pick-skill-source"),
  previewSkillAdd: (request: import("./skillTypes").SkillAddRequest & { expectedWorkspace: string | null }): Promise<import("./skillTypes").SkillPreview> => ipcRenderer.invoke("preview-skill-add", request),
  installSkillAdd: (id: string): Promise<import("./skillTypes").SkillInstallResult> => ipcRenderer.invoke("install-skill-add", id),
  getSettings: (): Promise<unknown> => ipcRenderer.invoke("get-settings"),
  retrySettingsRecovery: (): Promise<unknown> => ipcRenderer.invoke("retry-settings-recovery"),
  getTaskmasterSettings: (): Promise<unknown> => ipcRenderer.invoke("get-taskmaster-settings"),
  refreshTaskmasterModels: (provider: "codex" | "ollama", ollamaBaseUrl?: string): Promise<{ id: string; displayName: string }[]> => ipcRenderer.invoke("refresh-taskmaster-models", provider, ollamaBaseUrl),
  getBrainAnalysis: (workspacePath: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("get-brain-analysis", workspacePath),
  previewBrainRetention: (workspacePath: string, days: number): Promise<Record<string, unknown>> => ipcRenderer.invoke("preview-brain-retention", workspacePath, days),
  runBrainAnalysis: (workspacePath: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("run-brain-analysis", workspacePath),
  focusBrainAnalysis: (workspacePath: string, request: { snapshotId: string; conceptId: string }): Promise<Record<string, unknown>> =>
    ipcRenderer.invoke("focus-brain-analysis", workspacePath, request),
  cancelBrainAnalysis: (workspacePath: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("cancel-brain-analysis", workspacePath),
  getAdviceRecommendations: (workspacePath: string, expectedBackendUrl: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("get-advice-recommendations", workspacePath, expectedBackendUrl),
  getAdviceRecommendationInbox: (workspacePath: string, expectedBackendUrl: string, view: "to-review" | "in-progress" | "needs-attention" | "history"): Promise<Record<string, unknown>> => ipcRenderer.invoke("get-advice-recommendation-inbox", workspacePath, expectedBackendUrl, view),
  getAdviceRecommendation: (workspacePath: string, expectedBackendUrl: string, id: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("get-advice-recommendation", workspacePath, expectedBackendUrl, id),
  dismissAdviceRecommendation: (workspacePath: string, id: string, reason?: string): Promise<Record<string, unknown>> => ipcRenderer.invoke("dismiss-advice-recommendation", workspacePath, id, reason),
  acceptAdviceRecommendation: (workspacePath: string, id: string, options: TaskmasterAcceptOptions): Promise<Record<string, unknown>> => ipcRenderer.invoke("accept-advice-recommendation", workspacePath, id, options),
  onCodexDiagnosticsCleared: (callback: () => void) => {
    const handler = () => callback();
    ipcRenderer.on("codex-diagnostics:cleared", handler);
    return () => ipcRenderer.removeListener("codex-diagnostics:cleared", handler);
  },
  codexDiagnostics: (action: "start" | "finish" | "status" | "dismiss", subject: PeonCaptureTarget) =>
    ipcRenderer.invoke("codex-diagnostics", action, subject),
  peonCapture: {
    select: (subject: PeonCaptureTarget | null): Promise<void> => ipcRenderer.invoke("peon-capture:select", subject),
    arm: (): Promise<PeonCaptureView | null> => ipcRenderer.invoke("peon-capture:arm"),
    status: (): Promise<PeonCaptureView> => ipcRenderer.invoke("peon-capture:status"),
    preview: (): Promise<string> => ipcRenderer.invoke("peon-capture:preview"),
    save: (): Promise<PeonCaptureSaveResult> => ipcRenderer.invoke("peon-capture:save"),
    discard: (): Promise<void> => ipcRenderer.invoke("peon-capture:discard"),
    onInvalidated: (callback: () => void): (() => void) => {
      const handler = () => callback();
      ipcRenderer.on("peon-capture:invalidated", handler);
      return () => ipcRenderer.removeListener("peon-capture:invalidated", handler);
    },
  },
  applyDebugAttention: (id: string, attention: string, message?: string): Promise<void> =>
    ipcRenderer.invoke("apply-debug-attention", id, attention, message),
  getPrivacyAuthority: (): Promise<import("./privacyAuthority").PrivacyAuthorityView> => ipcRenderer.invoke("get-privacy-authority"),
  getPeonDisclosure: (): Promise<import("./privacyAuthority").PeonDisclosurePreview> => ipcRenderer.invoke("get-peon-disclosure"),
  preparePeonDisclosureReview: (updates?: import("./privacyAuthority").UpdateRequest): Promise<import("./privacyAuthority").PeonDisclosureReview> => ipcRenderer.invoke("prepare-peon-disclosure-review", updates),
  getTaskmasterDisclosure: (): Promise<import("./privacyAuthority").TaskmasterDisclosurePreview> => ipcRenderer.invoke("get-taskmaster-disclosure"),
  prepareTaskmasterDisclosureReview: (purpose: import("./privacyAuthority").TaskmasterReviewPurpose, updates?: import("./privacyAuthority").UpdateRequest): Promise<import("./privacyAuthority").TaskmasterDisclosureReview> => ipcRenderer.invoke("prepare-taskmaster-disclosure-review", purpose, updates),
  mutatePrivacyAuthority: (request: import("./privacyAuthority").PrivacyAuthorityMutation): Promise<import("./privacyAuthority").PrivacyAuthorityView> => ipcRenderer.invoke("mutate-privacy-authority", request),
  saveTaskmasterSettings: (settings: unknown): Promise<unknown> => ipcRenderer.invoke("save-taskmaster-settings", settings),
  verifyPeonProvider: (provider: string, ollamaBaseUrl?: string): Promise<unknown> =>
    ipcRenderer.invoke("verify-peon-provider", provider, ollamaBaseUrl),
  testAndApplyPeonProvider: (selection: unknown): Promise<unknown> =>
    ipcRenderer.invoke("test-and-apply-peon-provider", selection),
  getAppliedPeonProvider: (): Promise<unknown> => ipcRenderer.invoke("get-applied-peon-provider"),
  savePeonSelection: (selection: unknown): Promise<PeonSelectionSaveResult> => ipcRenderer.invoke("save-peon-selection", selection),
  saveHotkeys: (hotkeys: unknown): Promise<unknown> => ipcRenderer.invoke("save-hotkeys", hotkeys),
  saveRetention: (retention: unknown): Promise<{ ok: boolean; retentionApplyStatus?: { appliedRevision: number | null; appliedAt: string | null; lastApplyError: string | null } }> =>
    ipcRenderer.invoke("save-retention", retention),
  saveDebugSettings: (debug: unknown): Promise<unknown> => ipcRenderer.invoke("save-debug-settings", debug),
  getInitialAppearance: (): ResolvedAppearance => ipcRenderer.sendSync("get-initial-appearance-sync"),
  saveAppearance: (appearance: AppearanceSettings): Promise<{ ok: true; settings: RendererSettings; resolved: ResolvedAppearance }> =>
    ipcRenderer.invoke("save-appearance", appearance),
  onAppearanceChange: (callback: (appearance: ResolvedAppearance) => void): (() => void) => {
    const handler = (_event: Electron.IpcRendererEvent, appearance: ResolvedAppearance) => callback(appearance);
    ipcRenderer.on("orkworks:appearance-changed", handler);
    return () => ipcRenderer.removeListener("orkworks:appearance-changed", handler);
  },
  saveDesktopSessionNotifications: (enabled: boolean): Promise<void> => ipcRenderer.invoke("save-desktop-session-notifications", enabled),
  showSessionAttentionNotification: (id: string, kind?: "attention" | "auto_archive_warning"): Promise<boolean> =>
    kind === undefined
      ? ipcRenderer.invoke("show-session-attention-notification", id)
      : ipcRenderer.invoke("show-session-attention-notification", id, kind),
  closeSessionAttentionNotification: (id: string): Promise<void> => ipcRenderer.invoke("close-session-attention-notification", id),
  getProviderModels: (providerId: string): Promise<unknown> => ipcRenderer.invoke("get-provider-models", providerId),
  saveActiveHarnessesWithIntegrations: (ids: string[]): Promise<ActiveHarnessSaveResult> =>
    ipcRenderer.invoke("save-active-harnesses-with-integrations", ids),
  enableHarnessIntegrationImmediate: (ids: string[], adapterId: string, targetId: string): Promise<ActiveHarnessSaveResult> =>
    ipcRenderer.invoke("enable-harness-integration-immediate", ids, adapterId, targetId),
  getHarnessIntegrationStatus: (harnessId: string): Promise<unknown> =>
    ipcRenderer.invoke("get-harness-integration-status", harnessId),
  getGroupedHarnessIntegrationStatus: (adapterId: string, targetId: string): Promise<GroupedIntegrationStatusResult> =>
    ipcRenderer.invoke("get-grouped-harness-integration-status", adapterId, targetId),
  setHarnessCommandOverride: (harnessId: string, commandPath: string): Promise<unknown> =>
    ipcRenderer.invoke("set-harness-command-override", harnessId, commandPath),
  clearHarnessCommandOverride: (harnessId: string): Promise<unknown> =>
    ipcRenderer.invoke("clear-harness-command-override", harnessId),
  sessionApps: {
    codex: process.argv.includes("--orkworks-app-codex"),
    claude: process.argv.includes("--orkworks-app-claude"),
    vscode: process.argv.includes("--orkworks-app-vscode"),
    claudeSupported: process.platform === "darwin" || (process.platform === "win32" && process.arch === "x64"),
  },
  openSessionApp: (workspacePath: string, sessionId: string, destination: "native" | "vscode" = "native"): Promise<void> => ipcRenderer.invoke("open-session-app", workspacePath, sessionId, destination),
  openExternalLink: (url: string): Promise<void> => ipcRenderer.invoke("open-external-link", url),
  copyToClipboard: (text: string): Promise<void> => ipcRenderer.invoke("copy-to-clipboard", text),
  pasteIntoTerminal: (): Promise<void> => ipcRenderer.invoke("paste-into-terminal"),
  readGitChanges: (request: GitChangesRequest): Promise<GitChangesResult> => ipcRenderer.invoke("read-git-changes", request),
  sessionTitle: (request: SessionTitleRequest): Promise<SessionTitleResult> => ipcRenderer.invoke("session-title", request),
  sessionAttentionOverride: (request: SessionAttentionOverrideRequest): Promise<SessionAttentionOverrideResult> => ipcRenderer.invoke("session-attention-override", request),
  prepareStartupBugReport: (sessionId: string): Promise<StartupBugReportDiagnostics> => ipcRenderer.invoke("prepare-startup-bug-report", sessionId),
  getPlanContent: (sessionId: string, kind?: "design" | "implementation", selectionId?: string): Promise<string> => ipcRenderer.invoke("get-plan-content", sessionId, kind, selectionId),
  requestPlanReview: (sessionId: string, kind?: "design" | "implementation", selectionId?: string): Promise<void> => ipcRenderer.invoke("request-plan-review", sessionId, kind, selectionId),
  resetSavedPlanDocuments: (sessionId: string, recoveryId: string): Promise<void> => ipcRenderer.invoke("reset-saved-plan-documents", sessionId, recoveryId),
  useLatestPlanDocument: (sessionId: string, kind: "design" | "implementation", selectionId?: string): Promise<void> => ipcRenderer.invoke("use-latest-plan-document", sessionId, kind, selectionId),
  selectTerminalPlan: (sessionId: string, printedPath: string): Promise<{kind: "design" | "implementation"; selectionId: string; branch?: string | null} | undefined> => ipcRenderer.invoke("select-terminal-plan", sessionId, printedPath),
  setHotkeyCaptureActive: (active: boolean) => {
    ipcRenderer.send("orkworks:hotkey-capture-active", active);
  },
  onMenuCommand: (callback: (data: { action: string; panelId?: string }) => void) => {
    ipcRenderer.removeAllListeners("orkworks:menu-command");
    const handler = (_event: Electron.IpcRendererEvent, data: { action: string; panelId?: string }) => callback(data);
    ipcRenderer.on("orkworks:menu-command", handler);
    return () => {
      ipcRenderer.removeListener("orkworks:menu-command", handler);
    };
  },
  notifyPanelVisibility: (panelId: string, visible: boolean) => {
    ipcRenderer.send("orkworks:panel-visibility", { panelId, visible });
  },
});
