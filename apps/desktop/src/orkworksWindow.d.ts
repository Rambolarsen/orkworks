import type { GitChangesRequest, GitChangesResult } from "./gitChangesTypes";
import type { RecommendationInboxView, SessionAttention, WorkflowRecommendation, WorkspaceInfo } from "./api";
import type { AppearanceSettings, AppSettings, DebugSettings, HotkeySettings, ResolvedAppearance, RetentionSettings, SaveHotkeysResult } from "./appSettingsTypes";
import type { ProviderModelsResponse, RetentionApplyStatus, PeonAppliedState, PeonProviderVerificationResponse, PeonSelectionSaveResult, PeonSelection } from "./providerTypes";
import type { HarnessConfig, IntegrationStatusResult } from "./harnessTypes";

export type BackendLifecycleEvent =
  | { state: "picker"; failure?: WorkspaceLifecycleFailure }
  | { state: "opening" | "closing" }
  | { state: "starting" | "retrying" }
  | { state: "ready"; port: number; workspace: WorkspaceInfo | null; historyDiagnostic: WorkspaceHistoryDiagnostic | null }
  | { state: "unresolved"; failure: WorkspaceLifecycleFailure }
  | { state: "failed" | "exhausted"; message: string };

export interface UpdateCandidateIdentity {
  channel: "latest" | "nightly";
  version: string;
  tag: string;
  metadataUrl: string;
  metadataDigest: string;
  payloadDigest: string;
}

export interface UpdateCandidate {
  identity: UpdateCandidateIdentity;
  releaseNotes: string | null;
  publishedAt: string | null;
}

export type UpdateStatus =
  | { state: "unavailable"; reason: "development" | "unsupported-platform" | "unsupported-version"; sequence: number }
  | { state: "never-checked"; channel: "latest" | "nightly"; currentVersion: string; sequence: number }
  | { state: "checking"; channel: "latest" | "nightly"; currentVersion: string; sequence: number }
  | { state: "up-to-date"; channel: "latest" | "nightly"; currentVersion: string; checkedAt: string; sequence: number }
  | { state: "available"; currentVersion: string; candidate: UpdateCandidate; sequence: number }
  | { state: "downloading"; currentVersion: string; candidate: UpdateCandidate; progress: { percent: number; transferred: number; total: number }; sequence: number }
  | { state: "downloaded"; currentVersion: string; candidate: UpdateCandidate; sequence: number }
  | { state: "installing"; currentVersion: string; candidate: UpdateCandidate; sequence: number }
  | {
      state: "error";
      currentVersion: string;
      operation: "check" | "download" | "install";
      message: string;
      retryable: true;
      candidate?: UpdateCandidate;
      sequence: number;
    };
export type BackendRetryResult =
  | { ok: true; state: "ready" }
  | { ok: false; state: "picker" | "unresolved"; failure: WorkspaceLifecycleFailure };

export type WorkspaceLifecycleFailure = {
  code: "invalid_destination" | "cleanup_failed" | "cleanup_timeout" | "destination_conflict" | "readiness_failed" | "restoration_failed" | "quit_failed";
  message: string;
};

export type WorkspaceHistoryDiagnostic = {
  code: "corrupt_history" | "history_lock_timeout" | "history_write_failed" | "pin_limit_reached";
  message: string;
};

export type WorkspaceHistorySnapshot = {
  pinned: string[];
  recent: string[];
  diagnostic: WorkspaceHistoryDiagnostic | null;
};

export type InitialWorkspaceSnapshot = {
  workspace: WorkspaceInfo | null;
  historyDiagnostic: WorkspaceHistoryDiagnostic | null;
};

export type AcceptRecommendationOptions = {
  sessionId?: string;
  prompt?: string;
  packetRevision?: number;
  evidenceFingerprint?: string;
  idempotencyKey?: string;
};

export type LastCentralSurface = "terminal" | "review";
export type ShellPreferences = { sessionsWidth: number; inspectorWidth: number; sessionsVisible: boolean; inspectorPinned?: boolean; density: "low" | "high" };
export type ShellMemoryDiagnostic = "corrupt_record" | "unsupported_version" | "lock_timeout" | "write_failed" | "restore_failed" | "stale_revision" | "stale_workspace" | "invalid_input";
export type ShellMemoryResult = { ok: true } | { ok: false; diagnostic: ShellMemoryDiagnostic };
export type ShellMemoryRebuildResult = ShellMemoryResult | { ok: false; diagnostic: "user_cancelled" };
export type ShellLayoutSnapshot = { preferences: ShellPreferences; revision: number; diagnostic: ShellMemoryDiagnostic | null };
export type WorkspaceNavigationView = { lastCentralSurface: LastCentralSurface | null; revision: number; diagnostic: ShellMemoryDiagnostic | null };

export type IntegrationKey = {
  adapterId: string;
  targetId: string;
};

export type IntegrationConsumer = {
  harnessId: string;
  harnessName: string;
};

export type GroupedIntegrationStatus = {
  key: IntegrationKey;
  consumers: IntegrationConsumer[];
  status: {
    harnessId: string;
    enabled: boolean;
    toolDetected: boolean;
    registration: "unsupported" | "absent" | "installed" | "drifted" | "error";
    ownership: "none" | "ork_works" | "ambiguous";
    activation: "active" | "needs_trust" | "disabled" | "unknown" | "not_applicable";
    coverage: "full" | "limited" | "none";
    diagnostics: Array<{ code: string; message: string; action?: string }>;
    confirmation: {
      toolName: string;
      workspaceLabel: string;
      coverageSummary: string;
      relativePaths: string[];
      executableCodeWarning: boolean;
    } | null;
  };
};

export type GroupedIntegrationStatusResult =
  | { ok: true; group: GroupedIntegrationStatus }
  | { ok: false; error: string; code?: string };

export type ActiveHarnessIntegrationResult = {
  key: IntegrationKey;
  consumerHarnessIds: string[];
  operation: "install" | "repair" | "uninstall" | "skipped";
  outcome: "succeeded" | "failed" | "unsupported" | "stale_workspace";
  registration: "unsupported" | "absent" | "installed" | "drifted" | "error";
  activation: "active" | "needs_trust" | "disabled" | "unknown" | "not_applicable";
  coverage: "full" | "limited" | "none";
  diagnosticCode?: string;
  message?: string;
};

export type ActiveHarnessSaveResult = {
  activeHarnesses: {
    outcome: "persisted" | "failed" | "stale_workspace";
    message?: string;
  };
  integrations: Record<string, ActiveHarnessIntegrationResult>;
};

declare global {
  interface Window {
    orkworks: {
      platform: string;
      getBackendUrl: () => Promise<string>;
      /** Renderer credential for the sidecar API; absent in fixtures. */
      getBackendToken?: () => string;
      createSessionWithImages: (baseUrl: string, options: import("./harnessTypes").CreateSessionOptions) => Promise<import("./api").SessionInfo>;
      attachLiveSessionImages?: (
        baseUrl: string,
        options: {
          workspacePath: string;
          sessionId: string;
          images: Array<{ name: string; mimeType: string; dataBase64: string }>;
        },
      ) => Promise<{ paths: string[] }>;
      getPathForFile?: (file: File) => string;
      createManagedWorktreeSession: (baseUrl: string, options: import("./harnessTypes").CreateSessionOptions) => Promise<import("./api").SessionInfo>;
      removeManagedWorktree: (workspacePath: string, sessionId: string, token: string) => Promise<unknown>;
      retryBackend: () => Promise<BackendRetryResult>;
      getUpdateStatus: () => Promise<UpdateStatus>;
      checkForUpdates: () => Promise<UpdateStatus>;
      downloadUpdate: () => Promise<UpdateStatus>;
      requestUpdateInstall: () => Promise<UpdateStatus>;
      onUpdateStatus: (callback: (status: UpdateStatus) => void) => () => void;
      onBackendLifecycle: (callback: (event: BackendLifecycleEvent) => void) => () => void;
      getInitialWorkspace: () => Promise<InitialWorkspaceSnapshot>;
      openWorkspace: () => Promise<WorkspaceInfo | null>;
      getWorkspaceHistory: () => Promise<WorkspaceHistorySnapshot>;
      pinWorkspacePath: (path: string) => Promise<WorkspaceHistorySnapshot>;
      unpinWorkspacePath: (path: string) => Promise<WorkspaceHistorySnapshot>;
      forgetWorkspacePath: (path: string) => Promise<WorkspaceHistorySnapshot>;
      openRememberedWorkspace: (path: string) => Promise<WorkspaceInfo | null>;
      getLayout: () => Promise<string | null>;
      saveLayout: (json: string) => Promise<void>;
      getShellLayout: () => Promise<ShellLayoutSnapshot>;
      saveShellLayout: (preferences: ShellPreferences) => Promise<ShellMemoryResult>;
      resetShellLayout: () => Promise<ShellMemoryResult>;
      rebuildShellLayout: () => Promise<ShellMemoryRebuildResult>;
      getWorkspaceNavigation: () => Promise<WorkspaceNavigationView>;
      completeWorkspaceNavigation: (surface: LastCentralSurface) => Promise<ShellMemoryResult>;
      deleteWorkspaceNavigation: () => Promise<ShellMemoryResult>;
      rebuildWorkspaceNavigation: () => Promise<ShellMemoryRebuildResult>;
      saveApmExecutable: (path: string) => Promise<void>;
      getSkillInventory: () => Promise<import("./skillTypes").SkillInventory>;
    readSkillDetail: (id: string) => Promise<string>;
    pickSkillSource: () => Promise<string | null>;
    previewSkillAdd: (request: import("./skillTypes").SkillAddRequest & { expectedWorkspace: string | null }) => Promise<import("./skillTypes").SkillPreview>;
    installSkillAdd: (id: string) => Promise<import("./skillTypes").SkillInstallResult>;
    getSettings: () => Promise<AppSettings>;
    retrySettingsRecovery: () => Promise<AppSettings>;
      getTaskmasterSettings: () => Promise<import("./taskmasterSettings").TaskmasterSettingsStatus>;
      refreshTaskmasterModels: (provider: "codex" | "ollama", ollamaBaseUrl?: string) => Promise<{ id: string; displayName: string }[]>;
      getBrainAnalysis: (workspacePath: string) => Promise<Record<string, unknown>>;
      runBrainAnalysis: (workspacePath: string) => Promise<Record<string, unknown>>;
      cancelBrainAnalysis: (workspacePath: string) => Promise<Record<string, unknown>>;
      getAdviceReadinessStatus: (workspacePath: string) => Promise<Record<string, unknown>>;
      getAdviceImprovementStatus: (workspacePath: string) => Promise<Record<string, unknown>>;
      requestAdviceImprovement: (workspacePath: string) => Promise<Record<string, unknown>>;
      requestAdviceReadinessAssessment: (workspacePath: string) => Promise<Record<string, unknown>>;
      requestAdviceReadinessSuggestion: (workspacePath: string) => Promise<Record<string, unknown>>;
      getAdviceRunStatus: (workspacePath: string) => Promise<Record<string, unknown>>;
      requestAdviceAnalysis: (workspacePath: string) => Promise<Record<string, unknown>>;
      requestAdviceAssessment: (workspacePath: string) => Promise<Record<string, unknown>>;
      cancelAdviceImprovement: (workspacePath: string, runId: string) => Promise<Record<string, unknown>>;
      getAdviceRecommendations: (workspacePath: string, expectedBackendUrl: string) => Promise<Record<string, unknown>>;
      getAdviceRecommendationInbox: (workspacePath: string, expectedBackendUrl: string, view: RecommendationInboxView) => Promise<Record<string, unknown>>;
      getAdviceRecommendation: (workspacePath: string, expectedBackendUrl: string, id: string) => Promise<Record<string, unknown>>;
      runAdviceAudit: (workspacePath: string, expectedBackendUrl: string) => Promise<Record<string, unknown>>;
      dismissAdviceRecommendation: (workspacePath: string, id: string, reason?: string) => Promise<Record<string, unknown>>;
      acceptAdviceRecommendation: (workspacePath: string, id: string, options: AcceptRecommendationOptions) => Promise<Record<string, unknown>>;
      applyDebugAttention: (id: string, attention: SessionAttention, message?: string) => Promise<void>;
      getPrivacyAuthority: () => Promise<import("./privacyAuthority").PrivacyAuthorityView>;
      getPeonDisclosure: () => Promise<import("./privacyAuthority").PeonDisclosurePreview>;
      preparePeonDisclosureReview: () => Promise<import("./privacyAuthority").PeonDisclosureReview>;
      getTaskmasterDisclosure: () => Promise<import("./privacyAuthority").TaskmasterDisclosurePreview>;
      prepareTaskmasterDisclosureReview: (purpose: import("./privacyAuthority").TaskmasterReviewPurpose) => Promise<import("./privacyAuthority").TaskmasterDisclosureReview>;
      mutatePrivacyAuthority: (request: import("./privacyAuthority").PrivacyAuthorityMutation) => Promise<import("./privacyAuthority").PrivacyAuthorityView>;
      getInferenceTrust: () => Promise<import("./inferenceTrust").InferenceAdapterView[]>;
      approveInferenceAdapter: (request: import("./inferenceTrust").InferenceTrustRequest) => Promise<boolean>;
      revokeInferenceAdapter: (request: import("./inferenceTrust").InferenceTrustRequest) => Promise<void>;
    saveTaskmasterSettings: (settings: import("./taskmasterSettings").TaskmasterSettings) => Promise<import("./taskmasterSettings").TaskmasterSettingsStatus>;
      verifyPeonProvider: (provider: string, ollamaBaseUrl?: string) => Promise<PeonProviderVerificationResponse>;
      testAndApplyPeonProvider: (selection: PeonSelection) => Promise<PeonAppliedState>;
      getAppliedPeonProvider: () => Promise<PeonAppliedState>;
      savePeonSelection: (selection: PeonSelection) => Promise<PeonSelectionSaveResult>;
      saveHotkeys: (hotkeys: HotkeySettings) => Promise<SaveHotkeysResult>;
      saveRetention: (retention: RetentionSettings) => Promise<{ ok: boolean; retentionApplyStatus?: RetentionApplyStatus }>;
      saveDebugSettings: (debug: DebugSettings) => Promise<{ ok: true; settings: AppSettings }>;
      getInitialAppearance?: () => ResolvedAppearance;
      saveAppearance?: (appearance: AppearanceSettings) => Promise<{ ok: true; settings: AppSettings; resolved: ResolvedAppearance }>;
      onAppearanceChange?: (callback: (appearance: ResolvedAppearance) => void) => () => void;
      saveDesktopSessionNotifications: (enabled: boolean) => Promise<void>;
      showSessionAttentionNotification: (id: string, kind?: "attention" | "auto_archive_warning") => Promise<boolean>;
      closeSessionAttentionNotification: (id: string) => Promise<void>;
      getProviderModels: (providerId: string) => Promise<ProviderModelsResponse>;
      saveActiveHarnessesWithIntegrations: (ids: string[]) => Promise<ActiveHarnessSaveResult>;
      enableHarnessIntegrationImmediate: (ids: string[], adapterId: string, targetId: string) => Promise<ActiveHarnessSaveResult>;
      getHarnessIntegrationStatus: (harnessId: string) => Promise<IntegrationStatusResult>;
      getGroupedHarnessIntegrationStatus: (adapterId: string, targetId: string) => Promise<GroupedIntegrationStatusResult>;
      setHarnessCommandOverride: (
        harnessId: string,
        commandPath: string,
      ) => Promise<{ ok: true; harness: HarnessConfig } | { ok: false; error: string }>;
      clearHarnessCommandOverride: (
        harnessId: string,
      ) => Promise<{ ok: true } | { ok: false; error: string }>;
      inspectSessionApp: (workspacePath: string, sessionId: string, destination?: "native" | "vscode") => Promise<{ label: string; available: boolean; reason?: string; installed?: boolean }>;
      openSessionApp: (workspacePath: string, sessionId: string, destination?: "native" | "vscode") => Promise<void>;
      openExternalLink: (url: string) => Promise<void>;
      copyToClipboard?: (text: string) => Promise<void>;
      pasteIntoTerminal?: () => Promise<void>;
      readGitChanges: (request: GitChangesRequest) => Promise<GitChangesResult>;
      sessionTitle: (request: import("./sessionTitleTypes").SessionTitleRequest) => Promise<import("./sessionTitleTypes").SessionTitleResult>;
      sessionAttentionOverride?: (request: import("./sessionAttentionOverrideTypes").SessionAttentionOverrideRequest) => Promise<import("./sessionAttentionOverrideTypes").SessionAttentionOverrideResult>;
      prepareStartupBugReport?: (sessionId: string) => Promise<import("./startupBugReport").StartupBugReportDiagnostics>;
      getPlanContent: (sessionId: string, kind?: import("./api").PlanDocumentKind, selectionId?: string) => Promise<string>;
      requestPlanReview: (sessionId: string, kind?: import("./api").PlanDocumentKind, selectionId?: string) => Promise<void>;
      resetSavedPlanDocuments: (sessionId: string, recoveryId: string) => Promise<void>;
      useLatestPlanDocument: (sessionId: string, kind: import("./api").PlanDocumentKind, selectionId?: string) => Promise<void>;
      selectTerminalPlan: (sessionId: string, printedPath: string) => Promise<{kind: import("./api").PlanDocumentKind; selectionId: string; branch?: string | null} | undefined>;
      setHotkeyCaptureActive: (active: boolean) => void;
      onMenuCommand: (callback: (data: { action: string; panelId?: string }) => void) => () => void;
      notifyPanelVisibility: (panelId: string, visible: boolean) => void;
    };
  }
}
