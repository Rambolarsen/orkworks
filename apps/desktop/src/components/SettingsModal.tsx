import { lazy, Suspense, useCallback, useEffect, useRef, useState, type ReactNode, type SetStateAction } from "react";
import type { ActionsSourceStatus } from "../actionsOverview";
import ModalBackdrop from "./ModalBackdrop";
import { ChevronRight } from "lucide-react";
import { acceleratorFromKeyboardEvent } from "../hotkeyCapture";
import { formatHotkeyLabel } from "../hotkeyLabel";
import type { AppearanceSettings, AppSettings, DebugSettings, HotkeySettings, ResolvedTheme, RetentionSettings } from "../appSettingsTypes";
import { getCurrentResolvedAppearance, normalizeAppearanceSettings, previewAppearance, resolveAppearance, subscribeAppearance } from "../theme";
import { normalizeProviderSettings, type ProviderDefinition, type ProviderId, type ProviderSettings, type PeonSelection, type PeonAppliedState, type PeonProviderVerificationResponse } from "../providerTypes";
import { duplicateHarness, stripDerivedHarnessFields, type SessionInfo, type ProviderRuntimeResponse, type HarnessConfigEntry, type HarnessEditorMode, type HarnessListResponse, type HarnessMutationResponse } from "../api";
import {
  appliedPeonLabel,
  boundRetentionDays,
  optimisticTheme,
  parseRetentionDays,
  peonFeedback,
  peonApplyError,
  providerVerifyIdleLabel,
  toolSelectionFeedback,
  updateChannelLabel,
  updateStatusText,
  verifyElapsedSuffix,
} from "../settingsPresentation";
import HarnessConfigEditor from "./HarnessConfigEditor";
import CodingToolUsage from "./CodingToolUsage";
import type { HarnessConfig, HarnessEditorMetadata, IntegrationStatus, IntegrationStatusResult } from "../harnessTypes";
import {
  deriveIntegrationDisplayState,
  type IntegrationKey,
  type ActiveHarnessIntegrationResult,
  type ActiveHarnessSaveResult,
  type IntegrationDisplayState,
} from "../harnessIntegrationPresentation";
import { getHarnessDetectionStatus, integrationKeyForHarness, isHarnessDetected as isDetectedResult } from "../harnessDetection";
import { normalizeActiveHarnessIds, selectableHarnesses } from "../newSessionDialogState";
import { createSectionSaveScope, mergeIntegrationOperationFailures } from "../settingsController";
import HarnessCommandPathControl, { looksAbsolute } from "./HarnessCommandPathControl";
import HarnessDetectionStatus from "./HarnessDetectionStatus";
import HarnessIcon from "./HarnessIcon";
import Toggle, { ToggleStatusText } from "./Toggle";
import Button from "./Button";
import Input from "./Input";
import TaskmasterSettings from "./TaskmasterSettings";
import type { TaskmasterHistory } from "../privacyAuthority";
import WorkspaceInterest from "./WorkspaceInterest";
import PrivacyAuthoritySettings from "./PrivacyAuthoritySettings";
import BrainRetentionPreview from "./BrainRetentionPreview";
import AppearanceSettingsSection from "./AppearanceSettingsSection";
import type { UpdateStatus } from "../orkworksWindow";

type HotkeyAction = keyof HotkeySettings;

type ToolSaveRequest =
  | { kind: "modal"; ids: string[]; key?: undefined }
  | { kind: "tool"; ids: string[]; harnessId: string; key: IntegrationKey };

declare const __ORKLORE_PREVIEW_URL__: string | false;
const previewUrl = typeof __ORKLORE_PREVIEW_URL__ !== "undefined" && __ORKLORE_PREVIEW_URL__;

// Keep the build constant at the import site so headless bundles never resolve test fixtures.
const LocalTrial = typeof __ORKLORE_PREVIEW_URL__ !== "undefined" && __ORKLORE_PREVIEW_URL__
  ? lazy(() => import("./LocalTrial"))
  : null;

export type SettingsSection = "sharing-demo" | "privacy" | "tools" | "providers" | "recommendations" | "appearance" | "hotkeys" | "retention" | "notifications" | "updates" | "debug";

const NAV_ITEMS: Array<{ key: SettingsSection; label: string }> = [
  { key: "tools", label: "Coding tools" },
  { key: "providers", label: "Model providers" },
  { key: "privacy", label: "Privacy" },
  ...(previewUrl ? [{ key: "sharing-demo" as const, label: "Sharing demo" }] : []),
  { key: "recommendations", label: "Recommendations" },
  { key: "appearance", label: "Appearance" },
  { key: "hotkeys", label: "Hotkeys" },
  { key: "retention", label: "Session retention" },
  { key: "notifications", label: "Notifications" },
  { key: "updates", label: "Updates" },
  { key: "debug", label: "Debug & diagnostics" },
];

interface SettingsModalProps {
  sessions: readonly SessionInfo[];
  sessionsSourceStatus: ActionsSourceStatus;
  initialSection?: SettingsSection;
  focusUsage?: boolean;
  returnFocusTo?: HTMLElement;
  initialSettings: AppSettings;
  currentWorkspacePath: string | null;
  workspaceGeneration: number | null;
  sessionTrial?: ReactNode;
  taskmasterHistory?: TaskmasterHistory;
  updateStatus: UpdateStatus | null;
  updateCurrentVersion: string | null;
  updateChannel: "latest" | "nightly" | null;
  // App owns window.orkworks.onUpdateStatus and passes its latest snapshot here.
  onCheckForUpdates: () => void;
  onDownloadUpdate: () => void;
  harnesses: HarnessConfigEntry[];
  documentRevision: string | null;
  onRefreshHarnesses: () => Promise<HarnessListResponse>;
  activeHarnessIds: string[];
  providerRuntime: ProviderRuntimeResponse | null;
  onSectionChange: (section: SettingsSection) => void;
  onClose: () => void;
  onSaved: (settings: AppSettings) => void;
  onSaveDesktopSessionNotifications: (enabled: boolean) => Promise<void>;
  onSaveActiveHarnesses: (ids: string[], scope?: IntegrationKey) => Promise<ActiveHarnessSaveResult>;
}

const hotkeyRows: Array<{ action: HotkeyAction; label: string; optional?: boolean }> = [
  { action: "newSession", label: "New Session" },
  { action: "toggleSessionsPanel", label: "Sessions Panel" },
  { action: "toggleDetailPanel", label: "Detail Panel" },
  { action: "toggleTerminalPanel", label: "Terminal Panel" },
  { action: "toggleRecommendationsPanel", label: "Recommendations Panel" },
  { action: "openReview", label: "Review", optional: true },
  { action: "openChanges", label: "Changes", optional: true },
  { action: "toggleActionsPanel", label: "Actions", optional: true },
  { action: "nextAction", label: "Next Action", optional: true },
  { action: "jumpToNextAttentionSession", label: "Jump to Next Attention Session", optional: true },
  { action: "resetLayout", label: "Reset Layout", optional: true },
  { action: "jumpToSession", label: "Jump to Session", optional: true },
];

function renderHotkeyValue(accelerator: string | null) {
  if (accelerator === null) return "Unset";
  const platform = typeof window === "undefined" ? undefined : window.orkworks?.platform;
  const { visible, spoken } = formatHotkeyLabel(accelerator, platform);
  return (
    <>
      <span aria-hidden="true">{visible}</span>
      <span className="sr-only">{spoken}</span>
    </>
  );
}

const retentionDayRows: Array<{ field: "autoArchiveAfterDays" | "deleteArchivedAfterDays"; label: string; hint: string }> = [
  { field: "autoArchiveAfterDays", label: "Auto-archive inactive sessions after (days)", hint: "0 = off (default: 7)" },
  { field: "deleteArchivedAfterDays", label: "Delete archived sessions after (days)", hint: "0 = off (default: 30)" },
];


function jsonText(value: unknown): string {
  return `${JSON.stringify(value ?? {}, null, 2)}\n`;
}

function customHarnessStarter(): Record<string, unknown> {
  return {
    id: "my-tool",
    name: "My coding tool",
    launch: { kind: "command-template", command: "my-tool", args: [], modelPrefix: null },
    defaultModel: null,
    resume: null,
    models: null,
    peon: null,
    capacity: null,
    voice: null,
    minVersion: null,
    labelResetCommands: [],
  };
}

function editableHarnessDefinition(harness: HarnessConfigEntry): unknown {
  return stripDerivedHarnessFields(harness);
}

export default function SettingsModal({ sessions, sessionsSourceStatus, initialSection = "tools", focusUsage, returnFocusTo, initialSettings, currentWorkspacePath, workspaceGeneration, sessionTrial, taskmasterHistory, updateStatus, updateCurrentVersion, updateChannel, onCheckForUpdates, onDownloadUpdate, harnesses, documentRevision, onRefreshHarnesses, activeHarnessIds, providerRuntime, onSectionChange, onClose, onSaved, onSaveActiveHarnesses, onSaveDesktopSessionNotifications }: Readonly<SettingsModalProps>) {
  const savedSettingsRef = useRef<AppSettings>(clone(initialSettings));
  const [recoveryBusy, setRecoveryBusy] = useState(false);
  const [recoveryError, setRecoveryError] = useState<string | null>(null);
  async function retrySettingsRecovery() {
    if (recoveryBusy) return;
    setRecoveryBusy(true);
    setRecoveryError(null);
    try {
      const restored = await window.orkworks.retrySettingsRecovery();
      updateSavedSettings(restored);
      if (!restored.settingsRecoveryRequired && !restored.providerSettingsRestorePending) discardDraftsAndClose();
    } catch {
      setRecoveryError("Recovery could not complete. Inspect provider authority and retry.");
    } finally {
      setRecoveryBusy(false);
    }
  }
  const defaultHotkeys = initialSettings.defaultHotkeys;
  const toolHarnesses = selectableHarnesses(harnesses)
    .filter((h) => h.id !== "generic-shell")
    .sort((a, b) => a.name.localeCompare(b.name));
  const integrationHarnessStatusKey = toolHarnesses
    .map((h) => integrationKeyForHarness(h))
    .filter((key): key is IntegrationKey => key !== null)
    .map((key) => `${key.adapterId}/${key.targetId}`)
    .filter(Boolean)
    .filter((key, index, all) => all.indexOf(key) === index)
    .join("\0");
  const [activeSection, setActiveSection] = useState<SettingsSection>(initialSection);
  const recoveryRequired = initialSettings.settingsRecoveryRequired === true;
  const peonSettingsBlocked = recoveryRequired || initialSettings.providerSettingsRestorePending === true;
  const preferenceControlsBlocked = isPreferenceControlsBlocked(recoveryRequired, peonSettingsBlocked, activeSection);
  useEffect(() => {
    setActiveSection(initialSection);
  }, [initialSection]);
  const [draft, setDraft] = useState<HotkeySettings>(initialSettings.hotkeys);
  const [savedHotkeys, setSavedHotkeys] = useState<HotkeySettings>(initialSettings.hotkeys);
  const hotkeyDraftRevision = useRef(0);
  const sectionSaves = useRef({
    appearance: createSectionSaveScope(),
    hotkeys: createSectionSaveScope(),
    retention: createSectionSaveScope(),
    debug: createSectionSaveScope(),
    providers: createSectionSaveScope(),
  });
  const [capturing, setCapturing] = useState<HotkeyAction | null>(null);
  const [errors, setErrors] = useState<Partial<Record<HotkeyAction, string[]>>>({});
  const [hotkeySaveStatus, setHotkeySaveStatus] = useState<string | null>(null);
  const [retention, setRetention] = useState<RetentionSettings>(initialSettings.retention);
  const retentionRef = useRef<RetentionSettings>(clone(initialSettings.retention));
  const [retentionInputs, setRetentionInputs] = useState<{
    autoArchiveAfterDays: number | "";
    deleteArchivedAfterDays: number | "";
  }>({
    autoArchiveAfterDays: initialSettings.retention.autoArchiveAfterDays,
    deleteArchivedAfterDays: initialSettings.retention.deleteArchivedAfterDays,
  });
  const retentionSaveInFlightRef = useRef(0);
  const [retentionSaveStatus, setRetentionSaveStatus] = useState<string | null>(null);
  const [debugSettings, setDebugSettings] = useState<DebugSettings>(initialSettings.debug);
  const [debugSaveStatus, setDebugSaveStatus] = useState<string | null>(null);
  const [appearance, setAppearance] = useState(getCurrentResolvedAppearance);
  const [appearanceSaveStatus, setAppearanceSaveStatus] = useState<string | null>(null);
  useEffect(() => {
    const unsubscribe = subscribeAppearance(setAppearance);
    setAppearance(getCurrentResolvedAppearance());
    return unsubscribe;
  }, []);
  const [savingNotifications, setSavingNotifications] = useState(false);
  const [notificationSaveStatus, setNotificationSaveStatus] = useState<string | null>(null);
  const [providerDraft, setProviderDraft] = useState<ProviderSettings>(initialSettings.providers);
  const [providerSaveStatus, setProviderSaveStatus] = useState<"Applying Peon selection…" | "Saving Peon selection…" | "Saved" | null>(null);
  const initialPeonSelection = peonSelectionFromProviders(initialSettings.providers);
  const [peonSelection, setPeonSelection] = useState<PeonSelection>(initialPeonSelection);
  const [peonVerification, setPeonVerification] = useState<PeonProviderVerificationResponse | null>(null);
  const [peonRestoring, setPeonRestoring] = useState(initialSettings.peonSelectionRestoring === true);
  const [peonApplied, setPeonApplied] = useState<PeonAppliedState | null>(null);
  const [peonLocallyApplied, setPeonLocallyApplied] = useState(false);
  const [peonBusy, setPeonBusy] = useState(false);
  const [peonBusyElapsedSeconds, setPeonBusyElapsedSeconds] = useState(0);
  const [peonError, setPeonError] = useState<string | null>(null);
  const [unavailablePeonProvider, setUnavailablePeonProvider] = useState<string | null>(null);
  const [manualModelOverride, setManualModelOverride] = useState(false);
  const peonVerificationGeneration = useRef(0);
  const peonMutationGeneration = useRef(0);
  const peonModelDraftRevision = useRef(0);
  const modalLifecycleGeneration = useRef(0);
  const currentToolSaveRef = useRef<ToolSaveRequest | null>(null);
  const integrationStatusRequestGeneration = useRef(0);
  const [activeDraft, setActiveDraft] = useState<string[]>(() =>
    normalizeActiveHarnessIds(harnesses, activeHarnessIds),
  );
  const [activeSaveStatus, setActiveSaveStatus] = useState<string | null>(null);
  // The same request owns both rendered busy state and synchronous stale-result
  // checks. Starting another save or closing the modal revokes that ownership.
  const [toolSave, setToolSave] = useState<ToolSaveRequest | null>(null);
  function rowBusy(harnessId: string): boolean {
    return toolSave?.kind === "modal" || (toolSave?.kind === "tool" && toolSave.harnessId === harnessId);
  }
  const [detectionGenerations, setDetectionGenerations] = useState<Record<string, number>>({});
  const [detectionStatuses, setDetectionStatuses] = useState<Record<string, IntegrationStatusResult | undefined>>({});
  const [integrationStatuses, setIntegrationStatuses] = useState<Record<string, IntegrationStatusResult>>({});
  const [integrationOperationFailures, setIntegrationOperationFailures] = useState<Record<string, ActiveHarnessIntegrationResult>>({});
  const [integrationStatusGeneration, setIntegrationStatusGeneration] = useState(0);
  const [harnessEditor, setHarnessEditor] = useState<{
    mode: HarnessEditorMode;
    draftText: string;
    metadata: HarnessEditorMetadata;
  } | null>(null);
  const [harnessActionStatus, setHarnessActionStatus] = useState<string | null>(null);
  const [expandedTools, setExpandedTools] = useState<Record<string, boolean>>({});
  const verificationTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  function toggleToolExpanded(harnessId: string) {
    setExpandedTools((current) => ({ ...current, [harnessId]: !current[harnessId] }));
  }

  function invalidateAsyncState() {
    for (const scope of Object.values(sectionSaves.current)) scope.invalidate();
    modalLifecycleGeneration.current += 1;
    currentToolSaveRef.current = null;
    integrationStatusRequestGeneration.current += 1;
    peonVerificationGeneration.current += 1;
    if (verificationTimer.current) {
      clearTimeout(verificationTimer.current);
      verificationTimer.current = null;
    }
  }

  function refreshDetection(harnessId: string) {
    invalidateDetection(harnessId);
    void onRefreshHarnesses().catch(() => undefined);
  }

  function invalidateDetection(harnessId: string) {
    setDetectionGenerations((current) => ({
      ...current,
      [harnessId]: (current[harnessId] ?? 0) + 1,
    }));
    setIntegrationStatusGeneration((current) => current + 1);
  }

  const handleDetectionResult = useCallback((harnessId: string, result: IntegrationStatusResult | null) => {
    setDetectionStatuses((current) => ({ ...current, [harnessId]: result ?? undefined }));
  }, []);

  function isHarnessDetected(harnessId: string): boolean {
    return isDetectedResult(detectionStatuses[harnessId]);
  }

  function refreshDetections(harnessIds: readonly string[]) {
    if (harnessIds.length === 0) return;
    setDetectionGenerations((current) => {
      const next = { ...current };
      for (const harnessId of harnessIds) {
        next[harnessId] = (next[harnessId] ?? 0) + 1;
      }
      return next;
    });
    setIntegrationStatusGeneration((current) => current + 1);
  }

  useEffect(() => {
    if (!capturing) return;

    window.orkworks.setHotkeyCaptureActive(true);
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();

      if (event.key === "Escape") {
        setCapturing(null);
        return;
      }
      if ((event.key === "Backspace" || event.key === "Delete") && isBareKey(event)) {
        const row = hotkeyRows.find((item) => item.action === capturing);
        if (row?.optional) {
          updateHotkeyDraft((current) => ({ ...current, [capturing]: null }));
          setCapturing(null);
        }
        return;
      }

      const accelerator = acceleratorFromKeyboardEvent(event);
      if (accelerator) {
        updateHotkeyDraft((current) => ({ ...current, [capturing]: accelerator }));
        setCapturing(null);
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.orkworks.setHotkeyCaptureActive(false);
    };
  }, [capturing]);

  useEffect(() => {
    return () => {
      invalidateAsyncState();
    };
  }, []);

  useEffect(() => {
    if (!peonBusy) {
      setPeonBusyElapsedSeconds(0);
      return;
    }
    const startedAt = Date.now();
    const timer = setInterval(() => {
      setPeonBusyElapsedSeconds(Math.floor((Date.now() - startedAt) / 1000));
    }, 500);
    return () => clearInterval(timer);
  }, [peonBusy]);

  useEffect(() => {
    let mounted = true;
    void window.orkworks.getAppliedPeonProvider().then((applied) => {
      if (mounted) setPeonApplied(applied);
    }).catch(() => {
      if (mounted) setPeonError("Couldn't load the applied Peon configuration.");
    }).finally(() => {
      if (mounted) setPeonRestoring(false);
    });
    return () => { mounted = false; };
  }, []);

  useEffect(() => {
    if (!providerRuntime || providerRuntime.providers.length === 0) return;
    const definitions: ProviderDefinition[] = providerRuntime.providers.map((provider) => ({
      id: provider.id,
      label: provider.label,
      ...(provider.harnessId ? { harnessId: provider.harnessId } : {}),
      origin: provider.origin,
    }));
    setProviderDraft((current) => normalizeProviderSettings(current, definitions));
    const selectedProvider = peonSelection.provider;
    if (!definitions.some((definition) => definition.id === selectedProvider)) {
      setUnavailablePeonProvider(selectedProvider);
      setPeonVerification(null);
      setPeonLocallyApplied(false);
    } else {
      setUnavailablePeonProvider(null);
    }
  }, [peonSelection.provider, providerRuntime]);

  useEffect(() => {
    scheduleVerifyPeonSelection(initialPeonSelection, true);
    // The initial selection is intentionally verified once when the modal opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    let cancelled = false;
    const lifecycleGeneration = modalLifecycleGeneration.current;
    const requestGeneration = ++integrationStatusRequestGeneration.current;
    const integrationGroupKeys = integrationHarnessStatusKey === ""
      ? []
      : integrationHarnessStatusKey.split("\0");

    async function loadIntegrationStatuses() {
      if (integrationGroupKeys.length === 0) {
        if (cancelled || requestGeneration !== integrationStatusRequestGeneration.current || lifecycleGeneration !== modalLifecycleGeneration.current) return;
        setIntegrationStatuses({});
        return;
      }
      const entries = await Promise.all(
        integrationGroupKeys.map(async (groupKey) => {
          const [adapterId, targetId] = groupKey.split("/");
          try {
            return [groupKey, await window.orkworks.getGroupedHarnessIntegrationStatus(adapterId, targetId)] as const;
          } catch (error) {
            return [
              groupKey,
              { ok: false, error: error instanceof Error ? error.message : "Integration status unavailable." },
            ] as const;
          }
        }),
      );
      if (cancelled || requestGeneration !== integrationStatusRequestGeneration.current || lifecycleGeneration !== modalLifecycleGeneration.current) return;
      const groupedStatuses = Object.fromEntries(entries);
      const rowStatuses = Object.fromEntries(toolHarnesses
        .map((harness) => [harness, integrationKeyForHarness(harness)] as const)
        .filter((entry): entry is [HarnessConfigEntry, IntegrationKey] => entry[1] !== null)
        .map((harness) => {
          const [harnessConfig, key] = harness;
          const groupKey = `${key.adapterId}/${key.targetId}`;
          const groupedStatus = groupedStatuses[groupKey] as {
            ok: true;
            group: { status: IntegrationStatus; consumers: Array<{ harnessId: string; harnessName: string }> };
          } | { ok: false; error: string; code?: string } | undefined;
          return [harnessConfig.id, groupedStatus?.ok
            ? {
              ok: true,
              status: {
                ...groupedStatus.group.status,
                activeConsumerCount: groupedStatus.group.consumers.length,
              },
            }
            : { ok: false, error: groupedStatus?.error ?? "Integration status unavailable." }] as const;
        })) as Record<string, IntegrationStatusResult>;
      setIntegrationStatuses(rowStatuses);
    }

    void loadIntegrationStatuses();
    return () => {
      cancelled = true;
    };
  }, [integrationHarnessStatusKey, integrationStatusGeneration]);

  function updateSavedSettings(nextSettings: AppSettings) {
    const next = clone(nextSettings);
    savedSettingsRef.current = next;
    onSaved(next);
  }

  function mergeSavedSettings(partial: Partial<AppSettings>) {
    updateSavedSettings({ ...savedSettingsRef.current, ...partial });
  }

  function discardDraftsAndClose() {
    invalidateAsyncState();
    cancelHotkeyChanges();
    const savedRetention = clone(savedSettingsRef.current.retention);
    retentionRef.current = savedRetention;
    setRetention(savedRetention);
    setRetentionInputs({
      autoArchiveAfterDays: savedRetention.autoArchiveAfterDays,
      deleteArchivedAfterDays: savedRetention.deleteArchivedAfterDays,
    });
    setRetentionSaveStatus(null);
    setDebugSettings(clone(savedSettingsRef.current.debug));
    setDebugSaveStatus(null);
    setProviderDraft(clone(savedSettingsRef.current.providers));
    setProviderSaveStatus(null);
    setPeonSelection(peonSelectionFromProviders(savedSettingsRef.current.providers));
    setPeonVerification(null);
    setPeonLocallyApplied(false);
    setPeonBusy(false);
    setPeonError(null);
    setManualModelOverride(false);
    setActiveDraft(normalizeActiveHarnessIds(harnesses, activeHarnessIds));
    setActiveSaveStatus(null);
    setToolSave(null);
    setIntegrationStatuses({});
    setIntegrationOperationFailures({});
    setIntegrationStatusGeneration((current) => current + 1);
    onClose();
  }

  function retentionEquals(a: RetentionSettings, b: RetentionSettings): boolean {
    return a.version === b.version
      && a.autoArchiveAfterDays === b.autoArchiveAfterDays
      && a.autoArchiveActiveSessions === b.autoArchiveActiveSessions
      && a.deleteArchivedAfterDays === b.deleteArchivedAfterDays;
  }

  async function saveRetention(rt: RetentionSettings) {
    retentionRef.current = rt;
    setRetention(rt);
    setRetentionInputs({
      autoArchiveAfterDays: rt.autoArchiveAfterDays,
      deleteArchivedAfterDays: rt.deleteArchivedAfterDays,
    });
    if (retentionSaveInFlightRef.current === 0 && retentionEquals(rt, savedSettingsRef.current.retention)) {
      return;
    }
    const request = sectionSaves.current.retention.begin();
    retentionSaveInFlightRef.current += 1;
    setRetentionSaveStatus("Saving retention settings…");
    try {
      const result = await window.orkworks.saveRetention(rt);
      if (!result.ok) throw new Error("save-retention failed");
      request.commit(() => mergeSavedSettings({ retention: clone(rt) }));
      if (request.isCurrent()) setRetentionSaveStatus(result.retentionApplyStatus?.lastApplyError ? "Saved locally; sidecar pending" : "Saved");
    } catch {
      if (request.isCurrent()) setRetentionSaveStatus("Session retention could not be saved.");
    } finally {
      retentionSaveInFlightRef.current = Math.max(0, retentionSaveInFlightRef.current - 1);
    }
  }

  async function saveDesktopSessionNotifications() {
    const enabled = initialSettings.desktopSessionNotifications !== true;
    setSavingNotifications(true);
    setNotificationSaveStatus(null);
    try {
      await onSaveDesktopSessionNotifications(enabled);
      savedSettingsRef.current.desktopSessionNotifications = enabled;
      setNotificationSaveStatus("Notification settings saved.");
    } catch {
      setNotificationSaveStatus("Desktop notification settings could not be saved.");
    } finally {
      setSavingNotifications(false);
    }
  }

  async function saveAppearanceSettings(next: AppearanceSettings) {
    const request = sectionSaves.current.appearance.begin();
    // In Electron, nativeTheme.themeSource overrides matchMedia, so when switching
    // to "system" keep the current resolved theme optimistically until main responds.
    const optimisticResolved: ResolvedTheme = optimisticTheme(next.mode, getCurrentResolvedAppearance().resolvedTheme);
    setAppearanceSaveStatus("Saving appearance settings…");
    const finishPreview = previewAppearance({ ...next, resolvedTheme: optimisticResolved });
    try {
      const saveFn = window.orkworks.saveAppearance;
      if (!saveFn) {
        const osPrefersDark = window.matchMedia?.("(prefers-color-scheme: dark)")?.matches ?? true;
        const localResolved = resolveAppearance(next, osPrefersDark);
        finishPreview(localResolved);
        request.commit(() => mergeSavedSettings({ appearance: clone(next) }));
        if (request.isCurrent()) {
          setAppearanceSaveStatus("Saved");
        }
        return;
      }
      const result = await saveFn(next);
      if (!result?.ok) throw new Error("save rejected");
      const persisted = normalizeAppearanceSettings(result.settings.appearance ?? next);
      request.commit(() => mergeSavedSettings({ appearance: clone(persisted) }));
      const resolved = result.resolved ?? { ...persisted, resolvedTheme: optimisticResolved };
      finishPreview(resolved);
      if (!request.isCurrent()) return;
      setAppearanceSaveStatus("Saved");
    } catch {
      const authoritative = window.orkworks.getInitialAppearance?.();
      const osPrefersDark = window.matchMedia?.("(prefers-color-scheme: dark)")?.matches ?? true;
      const fallback = authoritative
        ? normalizeAppearanceSettings(authoritative)
        : normalizeAppearanceSettings(savedSettingsRef.current.appearance);
      const resolvedFallback = authoritative
        ? { ...fallback, resolvedTheme: authoritative.resolvedTheme }
        : resolveAppearance(fallback, osPrefersDark);
      // Roll back global app/terminal appearance even if the modal was closed
      // while the save was in flight, unless superseded by a newer appearance save.
      finishPreview(resolvedFallback);
      if (!request.isCurrent()) return;
      if (authoritative) {
        request.commit(() => mergeSavedSettings({ appearance: clone(fallback) }));
      }
      setAppearanceSaveStatus("Appearance settings could not be saved.");
    }
  }

  async function saveDebugSettings(debug: DebugSettings) {
    const request = sectionSaves.current.debug.begin();
    setDebugSaveStatus("Saving debug settings…");
    setDebugSettings(debug);
    try {
      const result = await window.orkworks.saveDebugSettings(debug);
      request.commit(() => mergeSavedSettings({ debug: clone(result.settings.debug) }));
      if (!request.isCurrent()) return;
      setDebugSettings(result.settings.debug);
      setDebugSaveStatus("Saved");
    } catch {
      if (request.isCurrent()) setDebugSaveStatus("Debug settings could not be saved.");
    }
  }

  // Turning a tool on takes over the job the removed per-row Reconcile
  // button used to do: it immediately persists and installs/repairs, rather
  // than waiting for the modal-wide Save. Turning a tool off stays a draft
  // change only — disable-time cleanup remains a Save-time retry action.
  function handleToolToggle(h: HarnessConfig) {
    const turningOn = !activeDraft.includes(h.id);
    if (turningOn && !isHarnessDetected(h.id)) return;
    const nextDraft = turningOn ? [...activeDraft, h.id] : activeDraft.filter((x) => x !== h.id);
    setActiveSaveStatus(null);
    setActiveDraft(nextDraft);
    if (!turningOn) return;
    const key = integrationKeyForHarness(h);
    if (key) void saveTools({ kind: "tool", ids: nextDraft, harnessId: h.id, key });
  }

  function updateIntegrationFailures(results: Record<string, ActiveHarnessIntegrationResult>) {
    setIntegrationOperationFailures((current) => mergeIntegrationOperationFailures(current, results));
  }

  async function saveTools(request: ToolSaveRequest) {
    currentToolSaveRef.current = request;
    setToolSave(request);
    setActiveSaveStatus(null);
    const isCurrent = () => currentToolSaveRef.current === request;
    const failureMessage = request.kind === "modal"
      ? "Couldn't save active coding tools."
      : "Couldn't enable this coding tool.";
    try {
      if (request.kind === "tool") {
        const detection = await getHarnessDetectionStatus(request.harnessId);
        if (!isCurrent()) return;
        setDetectionStatuses((current) => ({ ...current, [request.harnessId]: detection }));
        if (!isDetectedResult(detection)) {
          setActiveDraft((current) => current.filter((id) => id !== request.harnessId));
          setActiveSaveStatus(detection.ok ? "This coding tool is no longer available." : detection.error);
          return;
        }
      }
      const normalizedIds = normalizeActiveHarnessIds(harnesses, request.ids);
      const result = await onSaveActiveHarnesses(normalizedIds, request.key);
      if (!isCurrent()) return;
      if (result.activeHarnesses.outcome !== "persisted") {
        setActiveSaveStatus(result.activeHarnesses.message ?? failureMessage);
        return;
      }
      updateIntegrationFailures(result.integrations);
      refreshDetections([
        ...new Set(Object.values(result.integrations).flatMap((operation) => operation.consumerHarnessIds)),
      ]);
      setActiveDraft(normalizedIds);
    } catch {
      if (isCurrent()) setActiveSaveStatus(failureMessage);
    } finally {
      if (isCurrent()) {
        currentToolSaveRef.current = null;
        setToolSave(null);
      }
    }
  }

  function updateHotkeyDraft(update: SetStateAction<HotkeySettings>) {
    hotkeyDraftRevision.current += 1;
    setDraft(update);
    setHotkeySaveStatus(null);
  }

  async function saveHotkeysHandler() {
    const request = sectionSaves.current.hotkeys.begin();
    const draftRevision = hotkeyDraftRevision.current;
    const isCurrentDraft = () => request.isCurrent() && draftRevision === hotkeyDraftRevision.current;
    setHotkeySaveStatus("Saving hotkeys…");
    setErrors({});
    try {
      const result = await window.orkworks.saveHotkeys(draft);
      if (!result.ok) {
        if (isCurrentDraft()) {
          setErrors(result.errors);
          setHotkeySaveStatus("Hotkeys were not saved. Fix the highlighted shortcuts.");
        }
        return;
      }
      request.commit(() => {
        setSavedHotkeys(clone(result.settings.hotkeys));
        mergeSavedSettings({ hotkeys: clone(result.settings.hotkeys) });
      });
      if (!isCurrentDraft()) return;
      setDraft(clone(result.settings.hotkeys));
      setHotkeySaveStatus("Saved");
    } catch {
      if (isCurrentDraft()) setHotkeySaveStatus("Hotkeys could not be saved.");
    }
  }

  function restoreHotkeyDefaults() {
    updateHotkeyDraft(clone(defaultHotkeys));
    setErrors({});
  }

  function cancelHotkeyChanges() {
    setCapturing(null);
    updateHotkeyDraft(clone(savedHotkeys));
    setErrors({});
  }

  const savedToolIds = normalizeActiveHarnessIds(harnesses, activeHarnessIds);
  const toolsDirty = activeDraft.length !== savedToolIds.length || activeDraft.some(id => !savedToolIds.includes(id));
  function toolDisplayState(harness: HarnessConfig): IntegrationDisplayState {
    const enabled = savedToolIds.includes(harness.id);
    if (harness.integration === null) {
      if (rowBusy(harness.id)) {
        return {
          appearance: "in-progress",
          label: "updating",
          description: "Integration operation in progress.",
          tooltip: `OrkWorks is updating the ${harness.name} tool settings.`,
          glyph: "spinner",
        };
      }
      return enabled
        ? {
            appearance: "neutral",
            label: "no hook support",
            description: "Enabled. No OrkWorks hook support for this coding tool.",
            tooltip: `${harness.name} is enabled, but this coding tool has no OrkWorks hook capability.`,
            glyph: "neutral",
          }
        : {
            appearance: "off",
            label: "off",
            description: "Disabled. No OrkWorks integration remains.",
            tooltip: `${harness.name} is disabled and no OrkWorks-owned integration remains in this workspace.`,
            glyph: "neutral",
          };
    }

    const status = integrationStatuses[harness.id];
    if (!status) {
      return {
        appearance: "neutral",
        label: "checking status",
        description: "Checking integration status.",
        tooltip: `OrkWorks is checking the ${harness.name} integration status.`,
        glyph: "neutral",
      };
    }

    return deriveIntegrationDisplayState({
      harnessName: harness.name,
      enabled,
      status,
      operation: integrationOperationFailures[harness.id],
      inProgress: rowBusy(harness.id),
    });
  }

  const hotkeysDirty = hotkeyRows.some(({ action }) => (draft[action] ?? null) !== (savedHotkeys[action] ?? null));
  const retentionDayDirty = retentionInputs.autoArchiveAfterDays !== savedSettingsRef.current.retention.autoArchiveAfterDays
    || retentionInputs.deleteArchivedAfterDays !== savedSettingsRef.current.retention.deleteArchivedAfterDays;
  const retentionFeedback = effectiveRetentionFeedback(retentionDayDirty, retentionSaveStatus);

  const peonProviders = providerDraft.providers.filter((entry) => entry.enabled).map((entry) => entry.id).filter((id, index, all) => all.indexOf(id) === index);
  const providerLabels = new Map<string, string>((providerRuntime?.providers ?? []).map((provider) => [provider.id, provider.label]));
  const selectedProviderIsAvailable = peonProviders.includes(peonSelection.provider);
  const peonApplyMatches = doesPeonApplyMatch(peonApplied, peonSelection, peonLocallyApplied);
  const savedPeonSelection = canonicalPeonSelection(peonSelectionFromProviders(savedSettingsRef.current.providers));
  const currentPeonSelection = canonicalPeonSelection(peonSelection);
  const peonDirty = isPeonSelectionDirty(savedPeonSelection, currentPeonSelection);
  const providerFeedback = peonFeedback({ applyMatches: peonApplyMatches, dirty: peonDirty, saveStatus: providerSaveStatus });
  const peonOperationStatus = peonPendingOperationStatus(providerSaveStatus);
  const peonModelOptions = peonVerification?.modelOptions
    ?? (peonVerification?.models ?? []).map((id) => ({ id, displayName: id, reasoningEfforts: [], defaultReasoningEffort: null }));

  function editPeonModel() {
    peonModelDraftRevision.current += 1;
    setPeonLocallyApplied(false);
    if (peonVerification?.ok) setPeonError(null);
  }

  function canonicalPeonSelection(selection: PeonSelection): PeonSelection {
    return { ...selection, model: selection.model.trim(), reasoningEffort: selection.reasoningEffort?.trim() || null };
  }

  function scheduleVerifyPeonSelection(selection: PeonSelection, immediate = false) {
    if (verificationTimer.current !== null) {
      clearTimeout(verificationTimer.current);
      verificationTimer.current = null;
    }
    const requestGeneration = ++peonVerificationGeneration.current;
    // A fresh verification invalidates the transaction's matching Apply record.
    setPeonLocallyApplied(false);
    setProviderSaveStatus(status => status === "Saved" ? status : null);
    if (peonSettingsBlocked) {
      setPeonBusy(false);
      return;
    }
    setPeonBusy(true);
    setPeonError(null);
    setPeonVerification(null);
    if (immediate) {
      void verifyPeonSelection(selection, requestGeneration);
      return;
    }
    verificationTimer.current = setTimeout(() => {
      verificationTimer.current = null;
      void verifyPeonSelection(selection, requestGeneration);
    }, 300);
  }

  async function verifyPeonSelection(selection: PeonSelection, requestGeneration: number) {
    try {
      const result = await window.orkworks.verifyPeonProvider(selection.provider, selection.provider === "ollama" ? selection.ollamaBaseUrl : undefined);
      if (requestGeneration !== peonVerificationGeneration.current) return;
      setPeonVerification(result);
      if (result.ok && result.modelOptions) {
        setPeonSelection((current) => {
          const option = result.modelOptions?.find((candidate) => candidate.id === current.model);
          return current.provider === result.provider && !current.reasoningEffort && option?.defaultReasoningEffort
            ? { ...current, reasoningEffort: option.defaultReasoningEffort }
            : current;
        });
      }
      if (result.ok && selection.provider === "ollama" && result.ollamaBaseUrl) {
        setPeonSelection((current) => current.provider === "ollama"
          ? { ...current, ollamaBaseUrl: result.ollamaBaseUrl! }
          : current);
      }
      if (!result.ok) setPeonError("Provider verification failed.");
    } catch (error) {
      if (requestGeneration !== peonVerificationGeneration.current) return;
      setPeonError(error instanceof Error ? error.message : "Provider verification failed.");
    } finally {
      if (requestGeneration === peonVerificationGeneration.current) setPeonBusy(false);
    }
  }

  function beginPeonMutation() {
    const mutation = ++peonMutationGeneration.current;
    const verification = peonVerificationGeneration.current;
    const lifecycle = modalLifecycleGeneration.current;
    return () => mutation === peonMutationGeneration.current
      && verification === peonVerificationGeneration.current
      && lifecycle === modalLifecycleGeneration.current;
  }

  async function applyPeonSelection() {
    const requiresExplicitModel = peonSelection.provider !== "codex" || manualModelOverride;
    if (!peonVerification?.ok || (requiresExplicitModel && !peonSelection.model.trim())) return;
    const isCurrent = beginPeonMutation();
    const submittedDraftRevision = peonModelDraftRevision.current;
    const selection = canonicalPeonSelection(peonSelection);
    setPeonSelection(selection);
    setPeonBusy(true);
    setProviderSaveStatus("Applying Peon selection…");
    setPeonError(null);
    try {
      const applied = await window.orkworks.testAndApplyPeonProvider(selection);
      if (!isCurrent()) return;
      setPeonApplied(applied);
      setPeonLocallyApplied(true);
      setProviderSaveStatus(null);
    } catch (error) {
      if (isCurrent()) {
        setProviderSaveStatus(null);
        if (submittedDraftRevision === peonModelDraftRevision.current) {
          setPeonError(peonApplyError(error));
        }
      }
    } finally {
      if (isCurrent()) setPeonBusy(false);
    }
  }

  async function savePeonSelection() {
    if (!peonApplyMatches) return;
    const request = sectionSaves.current.providers.begin();
    const isCurrentMutation = beginPeonMutation();
    const submittedDraftRevision = peonModelDraftRevision.current;
    const isCurrent = () => request.isCurrent() && isCurrentMutation();
    setPeonBusy(true);
    setProviderSaveStatus("Saving Peon selection…");
    setPeonError(null);
    try {
      const result = await window.orkworks.savePeonSelection(peonSelection);
      if (!result.ok) throw new Error(result.error);
      request.commit(() => mergeSavedSettings({ providers: clone(result.settings.providers) }));
      if (!isCurrent()) return;
      setProviderDraft(result.settings.providers);
      setPeonLocallyApplied(false);
      setProviderSaveStatus("Saved");
    } catch (error) {
      if (isCurrent()) {
        setProviderSaveStatus(null);
        if (submittedDraftRevision === peonModelDraftRevision.current) {
          setPeonError(error instanceof Error ? error.message : "Peon Save failed.");
        }
      }
    } finally {
      if (isCurrent()) setPeonBusy(false);
    }
  }

  function openHarnessEditor(entry: HarnessConfigEntry) {
    const mode: HarnessEditorMode = entry.origin === "custom" ? "custom" : "override";
    setHarnessActionStatus(null);
    setHarnessEditor({
      mode,
      draftText: jsonText(mode === "override" ? entry.storedOverride : editableHarnessDefinition(entry)),
      metadata: { entry, documentRevision: documentRevision ?? entry.documentRevision ?? null },
    });
  }

  function openNewHarnessEditor() {
    setHarnessActionStatus(null);
    setHarnessEditor({
      mode: "create",
      draftText: jsonText(customHarnessStarter()),
      metadata: { documentRevision },
    });
  }

  async function duplicateHarnessForEditor(entry: HarnessConfigEntry) {
    setHarnessActionStatus("Preparing an independent copy…");
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      const result = await duplicateHarness(baseUrl, entry.id);
      const duplicateEntry: HarnessConfigEntry = {
        ...entry,
        ...(result.definition as Partial<HarnessConfigEntry>),
        id: result.proposedId,
        name: result.proposedName,
        origin: "custom",
        documentRevision: result.documentRevision,
      };
      setHarnessEditor({
        mode: "create",
        draftText: jsonText(result.definition),
        metadata: {
          entry: duplicateEntry,
          documentRevision: result.documentRevision,
          duplicateSourceId: entry.id,
        },
      });
      setHarnessActionStatus(null);
    } catch (error) {
      setHarnessActionStatus(error instanceof Error ? error.message : "Couldn't duplicate coding tool.");
    }
  }

  async function handleHarnessSaved(result: HarnessMutationResponse) {
    try {
      invalidateDetection(result.harness.id);
      await onRefreshHarnesses();
      setHarnessEditor(null);
      setHarnessActionStatus("Configuration saved.");
    } catch {
      setHarnessActionStatus("Configuration saved, but the coding tool list could not be refreshed.");
    }
    if (result.harness.origin === "custom") setActiveSection("tools");
  }

  async function handleHarnessDeleted() {
    try {
      await onRefreshHarnesses();
      setHarnessEditor(null);
      setHarnessActionStatus("Coding tool deleted.");
    } catch {
      setHarnessActionStatus("Coding tool deleted, but the coding tool list could not be refreshed.");
    }
  }

  async function handleHarnessRevisionConflict() {
    try {
      const refreshed = await onRefreshHarnesses();
      setHarnessEditor((current) => {
        if (!current) return current;
        const id = current.metadata.entry?.id;
        const entry = id ? refreshed.harnesses.find((candidate) => candidate.id === id) : undefined;
        return {
          ...current,
          metadata: {
            ...current.metadata,
            documentRevision: refreshed.documentRevision,
            ...(entry ? { entry } : {}),
          },
        };
      });
      setHarnessActionStatus("The latest configuration is loaded for comparison. Your draft is still here.");
    } catch {
      setHarnessActionStatus("The configuration changed elsewhere. Your draft is still here; refresh and retry.");
    }
  }

  return (
    <ModalBackdrop
      className="settings-backdrop"
      labelledBy="settings-title"
      focusOnOpen={focusUsage ? ".settings-tool-usage button" : undefined}
      returnFocusTo={returnFocusTo}
      onCancel={discardDraftsAndClose}
    >
      <section className="settings-modal">
        <header className="settings-modal-header">
          <div>
            <h2 id="settings-title">Settings</h2>
            <p>Each section saves or applies its own changes. Closing does not undo completed actions.</p>
          </div>
          <button className="settings-icon-button" type="button" onClick={discardDraftsAndClose} aria-label="Close settings">
            ×
          </button>
        </header>

        {peonSettingsBlocked && renderRecoveryBanner({
          recoveryRequired,
          recoveryBusy,
          currentWorkspacePath,
          recoveryError,
          onRetry: () => void retrySettingsRecovery(),
        })}
        <div className="settings-body">
          <nav className="settings-nav" aria-label="Settings sections">
            {NAV_ITEMS.map((item) => (
              <button
                key={item.key}
                type="button"
                className={`settings-nav-button${activeSection === item.key ? " settings-nav-button--active" : ""}`}
                aria-current={activeSection === item.key ? "page" : undefined}
                onClick={() => {
                  // Leaving the Hotkeys tab mid-capture would otherwise leave the
                  // window-level keydown listener armed with no visible target row,
                  // silently assigning the next keystroke typed anywhere else.
                  setCapturing(null);
                  setActiveSection(item.key);
                  onSectionChange(item.key);
                }}
              >
                {item.label}
              </button>
            ))}
          </nav>

          <div className="settings-content">
            {activeSection === "privacy" && (
              <WorkspaceInterest key={JSON.stringify([currentWorkspacePath, workspaceGeneration])}
                workspace={workspaceGeneration === null ? null : currentWorkspacePath} />
            )}
            {activeSection === "privacy" && sessionTrial}
            {LocalTrial && activeSection === "privacy" && currentWorkspacePath && workspaceGeneration !== null && (
              <Suspense fallback={null}>
                <LocalTrial key={JSON.stringify([currentWorkspacePath, workspaceGeneration])} />
              </Suspense>
            )}
            {previewUrl && activeSection === "sharing-demo" && (
              <iframe
                title="OrkLore development preview"
                src={`${previewUrl}#${appearance.resolvedTheme}/${appearance.palette}`}
                sandbox="allow-scripts"
                referrerPolicy="no-referrer"
                style={{ display: "block", width: "100%", height: "100%", border: 0 }}
              />
            )}
            {activeSection === "providers" && (
              <PrivacyAuthoritySettings
                taskmasterHistory={taskmasterHistory}
                key={JSON.stringify([currentWorkspacePath, workspaceGeneration, providerDraft.revision, peonApplied])}
                sessions={workspaceGeneration !== null && currentWorkspacePath && sessionsSourceStatus === "ready" ? sessions : null}
                appliedPeon={peonApplied}
                peonRestoring={peonRestoring}
                settingsRecoveryRequired={peonSettingsBlocked}
              />
            )}
            <fieldset className="settings-content-fieldset" disabled={preferenceControlsBlocked}>
            {activeSection === "tools" && (
              <div className="settings-section">
                {harnessEditor ? (
                  <HarnessConfigEditor
                    mode={harnessEditor.mode}
                    draftText={harnessEditor.draftText}
                    metadata={harnessEditor.metadata}
                    onCancel={() => setHarnessEditor(null)}
                    onSaved={handleHarnessSaved}
                    onDeleted={handleHarnessDeleted}
                    onRevisionConflict={handleHarnessRevisionConflict}
                  />
                ) : (<>
                  <h3>Active coding tools</h3>
                  <p className="settings-section-copy">
                    Shell is always available. Enabling a tool with integration saves all selections immediately.
                    Installs and repairs require confirmation.
                  </p>
                  {activeSaveStatus && <p className="settings-config-status" role="alert">{activeSaveStatus}</p>}
                  {currentWorkspacePath && workspaceGeneration !== null && (
                    <CodingToolUsage
                      key={JSON.stringify([workspaceGeneration, currentWorkspacePath, documentRevision, savedToolIds])}
                      tools={toolHarnesses.filter((tool) => savedToolIds.includes(tool.id))}
                    />
                  )}


                  <div className="settings-config-list">
                    {toolHarnesses.map((h) => {
                      const display = toolDisplayState(h);
                      const pending = !rowBusy(h.id) && activeDraft.includes(h.id) !== savedToolIds.includes(h.id);
                      const description = pending ? `Pending Save. Current integration: ${display.description}` : display.description;
                      const launch = h.launch.kind === "command-template" ? h.launch : undefined;
                      const isCommandTemplate = launch !== undefined;
                      const hasCustomPath = launch !== undefined && looksAbsolute(launch.command);
                      const expanded = Boolean(expandedTools[h.id]);
                      const statusId = `${h.id}-tool-status`;

                      return (
                        <div key={h.id} className="settings-config-item-row">
                          <div className="settings-config-item-header">
                            <button
                              type="button"
                              className="settings-config-item"
                              aria-expanded={expanded}
                              onClick={() => toggleToolExpanded(h.id)}
                            >
                              <HarnessIcon tool={h.name} size={16} />
                              <span>{h.name}</span>
                              <span className={`harness-origin-badge harness-origin-badge--${h.origin}`}>{h.origin}</span>
                              {pending && <span className="settings-config-status">Pending Save</span>}
                              {hasCustomPath && (
                                <span className="settings-config-custom-path-tell" title="This coding tool launches from a custom path.">
                                  custom path
                                </span>
                              )}
                              {/* onDetectionChanged=refreshDetection stays
                                  coupled through refreshGeneration-driven
                                  reloads and the shared refreshDetection path. */}
                              <HarnessDetectionStatus harnessId={h.id}
                                onResult={handleDetectionResult}
                                refreshGeneration={detectionGenerations[h.id] ?? 0}
                              />
                            </button>
                            <div className="settings-config-item-header-actions">
                              <Toggle
                                checked={activeDraft.includes(h.id)}
                                onChange={() => handleToolToggle(h)}
                                ariaLabel={h.name}
                                disabled={rowBusy(h.id) || (!activeDraft.includes(h.id) && !isHarnessDetected(h.id))}
                                visualState={pending ? "neutral" : display.appearance}
                                describedById={statusId}
                                tooltip={pending ? `Pending Save. ${display.tooltip}` : display.tooltip}
                              />
                              {/* Always in the accessibility tree, even while the
                                  visible copy below sits behind the collapsed
                                  subsection's native `hidden` attribute. */}
                              <span className="sr-only">
                                <ToggleStatusText id={statusId} description={description} glyph={display.glyph} />
                              </span>
                            </div>
                            <button
                              type="button"
                              className="settings-config-item-chevron"
                              aria-expanded={expanded}
                              aria-label={`${expanded ? "Collapse" : "Expand"} details for ${h.name}`}
                              onClick={() => toggleToolExpanded(h.id)}
                            >
                              <ChevronRight
                                aria-hidden="true"
                                size={18}
                                className={
                                  expanded
                                    ? "settings-config-item-chevron-icon settings-config-item-chevron-icon--expanded"
                                    : "settings-config-item-chevron-icon"
                                }
                              />
                            </button>
                          </div>
                          {/* Stays mounted while hidden (native `hidden` attribute, not
                              conditional rendering) so an in-progress, unsaved path edit
                              survives collapsing the disclosure instead of being discarded. */}
                          <div className="settings-config-item-subsection" hidden={!expanded}>
                            <ToggleStatusText description={description} glyph={display.glyph} />
                            <div className="settings-config-item-subsection-actions">
                              {h.origin !== "builtin" || h.id !== "generic-shell" ? (
                                <Button variant="secondary" size="sm" onClick={() => openHarnessEditor(h)}>
                                  {h.origin === "override" ? "Edit override" : "View config"}
                                </Button>
                              ) : null}
                              {h.id !== "generic-shell" && (
                                <Button variant="ghost" size="sm" onClick={() => void duplicateHarnessForEditor(h)}>
                                  Duplicate
                                </Button>
                              )}
                            </div>
                            {isCommandTemplate && (
                              <HarnessCommandPathControl
                                harnessId={h.id}
                                harnessName={h.name}
                                harness={h}
                                disabled={rowBusy(h.id)}
                                documentRevision={documentRevision}
                                onChanged={refreshDetection}
                              />
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>

                  <div className="settings-config-footer">
                    <p className="settings-save-feedback">
                      Turning off a tool or enabling one without integration creates a draft.
                      Save applies drafts, runs pending cleanup, and retries integrations that need attention.
                    </p>
                    <output className="settings-save-feedback">
                      {toolSelectionFeedback(toolSave?.kind, toolsDirty)}
                    </output>
                    <div className="settings-subsection-actions">
                      <Button
                        variant={toolsDirty ? "primary" : "secondary"}
                        size="sm"
                        onClick={() => void saveTools({ kind: "modal", ids: activeDraft })}
                        disabled={toolSave?.kind === "modal"}
                      >
                        {toolSave?.kind === "modal" ? "Saving..." : "Save"}
                      </Button>
                      <Button variant={toolsDirty ? "secondary" : "primary"} size="sm" onClick={openNewHarnessEditor}>
                        Add custom coding tool
                      </Button>
                      {harnessActionStatus && (
                        <span className="settings-config-status">{harnessActionStatus}</span>
                      )}
                    </div>
                  </div>
                </>)}
              </div>
            )}


            {activeSection === "recommendations" && (
              <TaskmasterSettings enabledToolIds={savedToolIds} />
            )}

            {activeSection === "appearance" && (
              <AppearanceSettingsSection
                appearance={normalizeAppearanceSettings(appearance)}
                resolvedTheme={appearance.resolvedTheme}
                saveStatus={appearanceSaveStatus}
                onChange={(next) => { void saveAppearanceSettings(next); }}
              />
            )}

            {activeSection === "notifications" && renderNotificationsSection({
              enabled: initialSettings.desktopSessionNotifications === true,
              savingNotifications,
              notificationSaveStatus,
              onToggle: () => void saveDesktopSessionNotifications(),
            })}

            {activeSection === "updates" && (
              <UpdatesSection
                status={updateStatus}
                currentVersion={updateCurrentVersion}
                channel={updateChannel}
                onCheck={onCheckForUpdates}
                onDownload={onDownloadUpdate}
              />
            )}

            {activeSection === "debug" && renderDebugSection({
              debugSettings,
              debugSaveStatus,
              onToggleShowSessionIds: () => {
                const next = { showSessionIds: !debugSettings.showSessionIds, rendererHealthLogMs: debugSettings.rendererHealthLogMs };
                setDebugSettings(next);
                saveDebugSettings(next);
              },
            })}

            {activeSection === "providers" && renderProvidersSection({
              peonSelection,
              peonProviders,
              providerLabels,
              selectedProviderIsAvailable,
              unavailablePeonProvider,
              peonBusy,
              peonOperationStatus,
              peonBusyElapsedSeconds,
              peonVerification,
              peonError,
              manualModelOverride,
              peonModelOptions,
              peonApplied,
              peonApplyMatches,
              providerFeedback,
              onSelectProvider: (provider) => {
                const next = { provider, model: "", reasoningEffort: null, ...(provider === "ollama" ? { ollamaBaseUrl: providerDraft.ollamaBaseUrl } : {}) };
                setPeonSelection(next);
                setUnavailablePeonProvider(null);
                setPeonLocallyApplied(false);
                scheduleVerifyPeonSelection(next, true);
              },
              onChangeOllamaBaseUrl: (ollamaBaseUrl) => {
                const next = { ...peonSelection, ollamaBaseUrl };
                setPeonSelection(next);
                setPeonLocallyApplied(false);
                scheduleVerifyPeonSelection(next);
              },
              onRefreshModels: () => scheduleVerifyPeonSelection(peonSelection, true),
              onSelectModel: (model) => {
                const option = peonModelOptions.find((candidate) => candidate.id === model);
                setPeonSelection({ ...peonSelection, model, reasoningEffort: option?.defaultReasoningEffort ?? null });
                editPeonModel();
              },
              onSelectReasoningEffort: (reasoningEffort) => {
                setPeonSelection({ ...peonSelection, reasoningEffort });
                editPeonModel();
              },
              onToggleManualModelOverride: (checked) => {
                setManualModelOverride(checked);
                editPeonModel();
                if (!checked) setPeonSelection({ ...peonSelection, model: "", reasoningEffort: null });
              },
              onChangeManualModel: (model) => {
                setPeonSelection({ ...peonSelection, model });
                editPeonModel();
              },
              onApply: () => void applyPeonSelection(),
              onSave: () => void savePeonSelection(),
            })}

            {activeSection === "hotkeys" && renderHotkeysSection({
              capturing,
              draft,
              errors,
              hotkeysDirty,
              hotkeySaveStatus,
              onStartCapture: setCapturing,
              onResetRow: (action) => {
                updateHotkeyDraft((current) => ({ ...current, [action]: defaultHotkeys[action] ?? null }));
              },
              onRestoreDefaults: restoreHotkeyDefaults,
              onCancel: cancelHotkeyChanges,
              onSave: () => void saveHotkeysHandler(),
            })}

            {activeSection === "retention" && renderRetentionSection({
              retention,
              retentionInputs,
              retentionDayDirty,
              retentionSaveStatus,
              retentionFeedback,
              onChangeDays: (field, rawValue) => {
                if (rawValue.trim() === "") {
                  setRetentionInputs((current) => ({ ...current, [field]: "" }));
                  return;
                }
                const v = parseRetentionDays(rawValue);
                if (v !== null) {
                  const bounded = boundRetentionDays(v);
                  retentionRef.current = { ...retentionRef.current, version: 2, [field]: bounded };
                  setRetention(retentionRef.current);
                  setRetentionInputs((current) => ({ ...current, [field]: bounded }));
                }
              },
              onBlurDays: (field, rawValue) => {
                const bounded = boundRetentionDays(parseRetentionDays(rawValue));
                void saveRetention({
                  ...retentionRef.current,
                  version: 2,
                  [field]: bounded,
                });
              },
              onToggleIdleActive: () => {
                void saveRetention({
                  ...retentionRef.current,
                  version: 2,
                  autoArchiveActiveSessions: !retentionRef.current.autoArchiveActiveSessions,
                });
              },
            })}
            </fieldset>
            {activeSection === "retention" && <BrainRetentionPreview key={currentWorkspacePath ?? "no-workspace"} workspacePath={currentWorkspacePath} />}
          </div>
        </div>
      </section>
    </ModalBackdrop>
  );
}

function isPreferenceControlsBlocked(
  recoveryRequired: boolean,
  peonSettingsBlocked: boolean,
  activeSection: SettingsSection,
): boolean {
  const desktopPreferenceSection = ["appearance", "notifications", "debug", "hotkeys", "retention", "providers"].includes(activeSection);
  return (recoveryRequired && desktopPreferenceSection)
    || (peonSettingsBlocked && activeSection === "providers");
}

function effectiveRetentionFeedback(retentionDayDirty: boolean, retentionSaveStatus: string | null): string | null {
  return retentionDayDirty && retentionSaveStatus === "Saved" ? null : retentionSaveStatus;
}

function doesPeonApplyMatch(
  peonApplied: PeonAppliedState | null,
  peonSelection: PeonSelection,
  peonLocallyApplied: boolean,
): boolean {
  if (!peonLocallyApplied || !peonApplied) return false;
  if (peonApplied.provider !== peonSelection.provider) return false;
  if ((peonApplied.model ?? "") !== peonSelection.model) return false;
  if ((peonApplied.reasoningEffort ?? null) !== (peonSelection.reasoningEffort ?? null)) return false;
  return peonSelection.provider !== "ollama" || peonApplied.ollamaBaseUrl === peonSelection.ollamaBaseUrl;
}

function isPeonSelectionDirty(saved: PeonSelection, current: PeonSelection): boolean {
  if (saved.provider !== current.provider) return true;
  if (saved.model !== current.model) return true;
  if (saved.reasoningEffort !== current.reasoningEffort) return true;
  return current.provider === "ollama" && saved.ollamaBaseUrl !== current.ollamaBaseUrl;
}

function peonPendingOperationStatus(
  providerSaveStatus: "Applying Peon selection…" | "Saving Peon selection…" | "Saved" | null,
): "Applying Peon selection…" | "Saving Peon selection…" | null {
  return providerSaveStatus === "Saved" ? null : providerSaveStatus;
}

function isPeonApplyDisabled({
  peonBusy,
  peonVerification,
  peonSelection,
  manualModelOverride,
}: Readonly<{
  peonBusy: boolean;
  peonVerification: PeonProviderVerificationResponse | null;
  peonSelection: PeonSelection;
  manualModelOverride: boolean;
}>): boolean {
  if (peonBusy || !peonVerification?.ok) return true;
  const requiresModel = peonSelection.provider !== "codex" || manualModelOverride;
  return requiresModel && !peonSelection.model.trim();
}

function renderRecoveryBanner({
  recoveryRequired,
  recoveryBusy,
  currentWorkspacePath,
  recoveryError,
  onRetry,
}: Readonly<{
  recoveryRequired: boolean;
  recoveryBusy: boolean;
  currentWorkspacePath: string | null;
  recoveryError: string | null;
  onRetry: () => void;
}>) {
  return (
    <div className="settings-section">
      <output>
        {recoveryRequired
          ? "Settings recovery is pending. Desktop preference writes are paused until Peon authority is durably revoked. Open a workspace and inspect Model providers → Workspace permissions if recovery fails."
          : "Peon provider settings have not finished restoring. Other desktop preferences remain available."}
      </output>
      <Button variant="secondary" size="sm" disabled={recoveryBusy || !currentWorkspacePath} onClick={onRetry}>
        {recoveryBusy ? "Recovering…" : "Retry settings recovery"}
      </Button>
      {recoveryError && <p role="alert">{recoveryError}</p>}
    </div>
  );
}

function renderNotificationSaveStatus(status: string | null) {
  if (!status) return null;
  if (status === "Notification settings saved.") {
    return <output className="settings-save-feedback">{status}</output>;
  }
  return <p role="alert" className="settings-save-feedback">{status}</p>;
}

function renderNotificationsSection({
  enabled,
  savingNotifications,
  notificationSaveStatus,
  onToggle,
}: Readonly<{
  enabled: boolean;
  savingNotifications: boolean;
  notificationSaveStatus: string | null;
  onToggle: () => void;
}>) {
  return (
    <div className="settings-section">
      <h3>Notifications</h3>
      <p className="settings-section-copy">Get a desktop alert when a session needs you while OrkWorks is in the background. The toggle saves immediately.</p>
      <Toggle
        checked={enabled}
        onChange={onToggle}
        disabled={savingNotifications}
        label="Desktop session alerts"
      />
      {savingNotifications
        ? <output className="settings-save-feedback">Saving notification settings…</output>
        : renderNotificationSaveStatus(notificationSaveStatus)}
    </div>
  );
}

function renderRetentionStyleStatus(status: string | null, errorMessage: string) {
  if (!status) return null;
  const className = `retention-status ${status === "Saved" ? "retention-status--ok" : ""}`;
  if (status === errorMessage) {
    return <div role="alert" className={className}>{status}</div>;
  }
  return <output className={className}>{status}</output>;
}

function renderDebugSection({
  debugSettings,
  debugSaveStatus,
  onToggleShowSessionIds,
}: Readonly<{
  debugSettings: DebugSettings;
  debugSaveStatus: string | null;
  onToggleShowSessionIds: () => void;
}>) {
  return (
    <div className="settings-section">
      <h3>Debug &amp; diagnostics</h3>
      <p className="settings-section-copy">
        Reveal internal metadata and Peon diagnostics in session details when you need to debug session state. The toggle saves immediately.
      </p>

      <Toggle
        checked={debugSettings.showSessionIds}
        onChange={onToggleShowSessionIds}
        label="Show debug metadata"
      />

      {renderRetentionStyleStatus(debugSaveStatus, "Debug settings could not be saved.")}
    </div>
  );
}

type PeonModelOption = NonNullable<PeonProviderVerificationResponse["modelOptions"]>[number];

function renderPeonReasoningEffort({
  peonModelOptions,
  peonSelection,
  manualModelOverride,
  onSelectReasoningEffort,
}: Readonly<{
  peonModelOptions: PeonModelOption[];
  peonSelection: PeonSelection;
  manualModelOverride: boolean;
  onSelectReasoningEffort: (effort: string | null) => void;
}>) {
  const selectedModel = peonModelOptions.find((model) => model.id === peonSelection.model);
  if (!selectedModel || selectedModel.reasoningEfforts.length === 0) return null;
  return (
    <>
      <label className="provider-label" htmlFor="peon-reasoning-effort">Reasoning effort</label>
      <select
        id="peon-reasoning-effort"
        className="provider-model-select"
        disabled={manualModelOverride}
        value={peonSelection.reasoningEffort ?? selectedModel.defaultReasoningEffort ?? ""}
        onChange={(event) => onSelectReasoningEffort(event.target.value || null)}
      >
        {selectedModel.reasoningEfforts.map((effort) => (
          <option key={effort.id} value={effort.id}>
            {effort.id}{effort.description ? ` — ${effort.description}` : ""}
          </option>
        ))}
      </select>
    </>
  );
}

function renderProvidersSection({
  peonSelection,
  peonProviders,
  providerLabels,
  selectedProviderIsAvailable,
  unavailablePeonProvider,
  peonBusy,
  peonOperationStatus,
  peonBusyElapsedSeconds,
  peonVerification,
  peonError,
  manualModelOverride,
  peonModelOptions,
  peonApplied,
  peonApplyMatches,
  providerFeedback,
  onSelectProvider,
  onChangeOllamaBaseUrl,
  onRefreshModels,
  onSelectModel,
  onSelectReasoningEffort,
  onToggleManualModelOverride,
  onChangeManualModel,
  onApply,
  onSave,
}: Readonly<{
  peonSelection: PeonSelection;
  peonProviders: ProviderId[];
  providerLabels: Map<string, string>;
  selectedProviderIsAvailable: boolean;
  unavailablePeonProvider: string | null;
  peonBusy: boolean;
  peonOperationStatus: string | null;
  peonBusyElapsedSeconds: number;
  peonVerification: PeonProviderVerificationResponse | null;
  peonError: string | null;
  manualModelOverride: boolean;
  peonModelOptions: PeonModelOption[];
  peonApplied: PeonAppliedState | null;
  peonApplyMatches: boolean;
  providerFeedback: string | null;
  onSelectProvider: (provider: ProviderId) => void;
  onChangeOllamaBaseUrl: (value: string) => void;
  onRefreshModels: () => void;
  onSelectModel: (model: string) => void;
  onSelectReasoningEffort: (effort: string | null) => void;
  onToggleManualModelOverride: (checked: boolean) => void;
  onChangeManualModel: (model: string) => void;
  onApply: () => void;
  onSave: () => void;
}>) {
  const applyDisabled = isPeonApplyDisabled({ peonBusy, peonVerification, peonSelection, manualModelOverride });
  const catalogObservedLabel = peonVerification?.catalogObservedAt
    ? new Date(peonVerification.catalogObservedAt).toLocaleString()
    : "an earlier check";

  return (
    <div className="settings-section">
      <h3>Model providers</h3>
      <p className="settings-section-copy">
        Choose the one provider and model Peon should use. Selecting a provider verifies it before models are shown. Apply tests and changes the running configuration; Save persists the applied selection. Refreshing models requires Apply again. Workspace permission controls above have their own actions.
      </p>

      <div className="provider-list">
        <div className="provider-card">
          <label className="provider-label" htmlFor="peon-provider">Peon provider</label>
          <select id="peon-provider" className="provider-model-select" value={peonSelection.provider} onChange={(event) => onSelectProvider(event.target.value as ProviderId)}>
            {!selectedProviderIsAvailable && <option value={peonSelection.provider} disabled>{peonSelection.provider} (unavailable)</option>}
            {peonProviders.map((provider) => <option key={provider} value={provider}>{providerLabels.get(provider) ?? provider}</option>)}
          </select>
          {unavailablePeonProvider && (
            <div role="alert" className="provider-verify-status">
              The previously selected provider “{unavailablePeonProvider}” is no longer available. Choose another provider; OrkWorks will not switch automatically.
            </div>
          )}
          {peonSelection.provider === "ollama" && <Input aria-label="Peon Ollama base URL" value={peonSelection.ollamaBaseUrl ?? ""} onChange={(event) => onChangeOllamaBaseUrl(event.target.value)} placeholder="http://127.0.0.1:11434" />}
          <div role="status" aria-live="polite" className="provider-verify-status">{peonBusy ? <><span className="provider-verify-spinner" aria-hidden="true" />{peonOperationStatus ?? "Verifying provider…"}<span aria-hidden="true">{verifyElapsedSuffix(peonBusyElapsedSeconds)}</span></> : providerVerifyIdleLabel({ verified: !!peonVerification?.ok, failed: !!peonError })}</div>
          {peonError && <p role="alert" className="provider-verify-status">{peonError}</p>}
          <Button variant="secondary" size="sm" disabled={peonBusy} onClick={onRefreshModels}>Refresh models</Button>
          <label className="provider-label" htmlFor="peon-model">Peon model</label>
          <select id="peon-model" className="provider-model-select" disabled={manualModelOverride || !peonVerification?.ok} value={manualModelOverride ? "" : peonSelection.model} onChange={(event) => onSelectModel(event.target.value)}>
            <option value="">Select a verified model</option>
            {peonModelOptions.map((model) => <option key={model.id} value={model.id}>{model.displayName}</option>)}
          </select>
          {renderPeonReasoningEffort({ peonModelOptions, peonSelection, manualModelOverride, onSelectReasoningEffort })}
          <label><input type="checkbox" checked={manualModelOverride} onChange={(event) => onToggleManualModelOverride(event.target.checked)} /> Enter model manually</label>
          {manualModelOverride && <input className="provider-model-select" type="text" aria-label="Peon model name" value={peonSelection.model} onChange={(event) => onChangeManualModel(event.target.value)} placeholder="Enter model name" />}
          <datalist id="peon-selected-models">{peonModelOptions.map((model) => <option key={model.id} value={model.id} />)}</datalist>
          <div className="provider-label">Applied Peon configuration</div>
          <output>{appliedPeonLabel(peonApplied)}</output>
          {peonVerification?.catalogStale && <div className="provider-verify-status">Using the last known model catalog from {catalogObservedLabel}; refresh when the coding tool is updated.</div>}
          {peonVerification?.ok && peonVerification.capabilities.modelDiscovery && peonVerification.models.length === 0 && <div className="provider-verify-status">Live model discovery is unavailable. You can use the coding tool’s default model or enter one manually.</div>}
          <Button variant="secondary" size="sm" disabled={applyDisabled} onClick={onApply}>Apply</Button>
          <Button variant="primary" size="sm" disabled={peonBusy || !peonApplyMatches} onClick={onSave}>Save</Button>
        </div>
      </div>

      {!peonBusy && providerFeedback && (
        <output className={`retention-status ${providerFeedback === "Saved" ? "retention-status--ok" : ""}`}>
          {providerFeedback}
        </output>
      )}
    </div>
  );
}

function hotkeyStatusRole(hotkeySaveStatus: string | null): "alert" | "status" {
  if (hotkeySaveStatus && (hotkeySaveStatus.includes("not saved") || hotkeySaveStatus.includes("could not"))) {
    return "alert";
  }
  return "status";
}

function hotkeyStatusText(hotkeySaveStatus: string | null, hotkeysDirty: boolean): string {
  if (hotkeySaveStatus !== null) return hotkeySaveStatus;
  return hotkeysDirty ? "Unsaved hotkey changes — Save to apply." : "No unsaved changes.";
}

function renderHotkeysSection({
  capturing,
  draft,
  errors,
  hotkeysDirty,
  hotkeySaveStatus,
  onStartCapture,
  onResetRow,
  onRestoreDefaults,
  onCancel,
  onSave,
}: Readonly<{
  capturing: HotkeyAction | null;
  draft: HotkeySettings;
  errors: Partial<Record<HotkeyAction, string[]>>;
  hotkeysDirty: boolean;
  hotkeySaveStatus: string | null;
  onStartCapture: (action: HotkeyAction) => void;
  onResetRow: (action: HotkeyAction) => void;
  onRestoreDefaults: () => void;
  onCancel: () => void;
  onSave: () => void;
}>) {
  return (
    <div className="settings-section">
      <h3>Hotkeys</h3>
      <p className="settings-section-copy">Changes apply after Save and update the native Electron menu.</p>

      <div className="hotkey-list">
        {hotkeyRows.map((row) => (
          <div className={`hotkey-row ${capturing === row.action ? "hotkey-row--capturing" : ""}`} key={row.action}>
            <div className="hotkey-row-label">
              <div className="hotkey-label">{row.label}</div>
              {errors[row.action]?.map((error) => (
                <div role="alert" className="hotkey-error" key={error}>{error}</div>
              ))}
            </div>
            <div className="hotkey-row-controls">
              <kbd className="hotkey-value">
                {capturing === row.action ? "Press shortcut..." : renderHotkeyValue(draft[row.action] ?? null)}
              </kbd>
              <Button variant="ghost" size="sm" onClick={() => onStartCapture(row.action)}>Edit</Button>
              <Button variant="ghost" size="sm" onClick={() => onResetRow(row.action)}>Reset</Button>
            </div>
          </div>
        ))}
      </div>

      <div className="settings-subsection-actions">
        <Button variant="secondary" size="sm" onClick={onRestoreDefaults}>Restore defaults</Button>
        <Button variant="ghost" size="sm" onClick={onCancel} disabled={!hotkeysDirty}>Cancel</Button>
        <Button variant="primary" size="sm" onClick={onSave} disabled={!hotkeysDirty || capturing !== null}>
          Save
        </Button>
        <span
          role={hotkeyStatusRole(hotkeySaveStatus)}
          className={`settings-subsection-status ${hotkeySaveStatus === "Saved" ? "settings-subsection-status--ok" : ""}`}
        >
          {hotkeyStatusText(hotkeySaveStatus, hotkeysDirty)}
        </span>
      </div>
    </div>
  );
}

type RetentionDayField = "autoArchiveAfterDays" | "deleteArchivedAfterDays";

function renderRetentionSection({
  retention,
  retentionInputs,
  retentionDayDirty,
  retentionSaveStatus,
  retentionFeedback,
  onChangeDays,
  onBlurDays,
  onToggleIdleActive,
}: Readonly<{
  retention: RetentionSettings;
  retentionInputs: { autoArchiveAfterDays: number | ""; deleteArchivedAfterDays: number | "" };
  retentionDayDirty: boolean;
  retentionSaveStatus: string | null;
  retentionFeedback: string | null;
  onChangeDays: (field: RetentionDayField, rawValue: string) => void;
  onBlurDays: (field: RetentionDayField, rawValue: string) => void;
  onToggleIdleActive: () => void;
}>) {
  return (
    <div className="settings-section">
      <h3>Session Retention</h3>
      <p className="settings-section-copy">
        Automatically archive inactive sessions and clean up older archived history. Day values save when you leave the field; the toggle saves immediately. Changes take effect within 5 minutes.
      </p>

      <div className="retention-list">
        <div className="retention-row">
          <label className="retention-label" htmlFor="retention-auto-archive-days">{retentionDayRows[0].label}</label>
          <Input
            id="retention-auto-archive-days"
            aria-describedby="retention-auto-archive-hint"
            type="number"
            min={0}
            max={999}
            style={{ width: 72 }}
            value={retentionInputs.autoArchiveAfterDays}
            onChange={(e) => onChangeDays("autoArchiveAfterDays", e.target.value)}
            onBlur={(e) => onBlurDays("autoArchiveAfterDays", e.target.value)}
          />
          <span className="retention-hint" id="retention-auto-archive-hint">{retentionDayRows[0].hint}</span>
        </div>

        <div className="retention-row retention-row--toggle">
          <div className="retention-toggle-copy">
            <div className="retention-label">Include idle active sessions</div>
            <span className="retention-hint">
              Shows an advance warning and grace window before closing and archiving an idle active session.
            </span>
          </div>
          <Toggle
            checked={retention.autoArchiveActiveSessions}
            onChange={onToggleIdleActive}
            label="Include idle active sessions"
          />
        </div>

        <div className="retention-row">
          <label className="retention-label" htmlFor="retention-delete-archived-days">{retentionDayRows[1].label}</label>
          <Input
            id="retention-delete-archived-days"
            aria-describedby="retention-delete-archived-hint"
            type="number"
            min={0}
            max={999}
            style={{ width: 72 }}
            value={retentionInputs.deleteArchivedAfterDays}
            onChange={(e) => onChangeDays("deleteArchivedAfterDays", e.target.value)}
            onBlur={(e) => onBlurDays("deleteArchivedAfterDays", e.target.value)}
          />
          <span className="retention-hint" id="retention-delete-archived-hint">{retentionDayRows[1].hint}</span>
        </div>
      </div>

      <p className="retention-note">
        Favorited sessions and archived sessions with dirty managed worktrees are protected from automatic archiving and deletion.
      </p>

      {retentionDayDirty && retentionSaveStatus !== "Saving retention settings…" && (
        <output className="settings-save-feedback">Unsaved day value — saves when you leave the field.</output>
      )}
      {renderRetentionStyleStatus(retentionFeedback, "Session retention could not be saved.")}
    </div>
  );
}

function UpdatesSection({ status, currentVersion, channel, onCheck, onDownload }: Readonly<{
  status: UpdateStatus | null;
  currentVersion: string | null;
  channel: "latest" | "nightly" | null;
  onCheck: () => void;
  onDownload: () => void;
}>) {
  const candidate = status && "candidate" in status ? status.candidate : undefined;
  const statusText = updateStatusText(status);

  return (
    <div className="settings-section">
      <h3>Updates</h3>
      <p className="settings-section-copy">Check for and download signed OrkWorks updates when you choose.</p>
      <p className="updates-warning">In-app installation is currently unavailable on Windows and macOS. Install the signed release manually.</p>

      <dl className="updates-details">
        <div><dt>Current version</dt><dd>{currentVersion ?? "Unavailable"}</dd></div>
        <div><dt>Channel</dt><dd>{updateChannelLabel(channel)}</dd></div>
        {candidate && <div><dt>Available version</dt><dd>{candidate.identity.version}</dd></div>}
        {candidate && <div><dt>Release tag</dt><dd>{candidate.identity.tag}</dd></div>}
      </dl>

      <div className="updates-status" role="status" aria-live="polite">{statusText}</div>

      {status?.state === "downloading" && (
        <div className="updates-progress">
          <progress max={100} value={status.progress.percent} />
          <span>{Math.round(status.progress.percent)}% ({status.progress.transferred.toLocaleString()} / {status.progress.total.toLocaleString()} bytes)</span>
        </div>
      )}

      {candidate?.releaseNotes && (
        <div className="updates-release-notes">
          <h4>Release notes</h4>
          <p>{candidate.releaseNotes}</p>
        </div>
      )}

      {status?.state === "error" && <div className="updates-error" role="alert">{status.message}</div>}

      <div className="updates-actions">
        {(!status || status.state === "never-checked" || status.state === "checking" || status.state === "up-to-date" || status.state === "unavailable") && (
          <Button variant="primary" onClick={onCheck} disabled={!status || status.state === "checking" || status.state === "unavailable"}>
            Check for updates
          </Button>
        )}
        {(status?.state === "available" || status?.state === "downloading") && (
          <Button variant="primary" onClick={onDownload} disabled={status.state === "downloading"}>
            Download update
          </Button>
        )}
        {status?.state === "error" && <Button variant="primary" onClick={onCheck}>Retry</Button>}
      </div>
    </div>
  );
}

function isBareKey(event: KeyboardEvent): boolean {
  return !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
}

function clone<T>(value: T): T {
  return structuredClone(value);
}

function peonSelectionFromProviders(providers: ProviderSettings): PeonSelection {
  return providers.peonSelection ?? {
    provider: "ollama",
    model: providers.peonModel ?? "",
    ollamaBaseUrl: providers.ollamaBaseUrl,
  };
}
