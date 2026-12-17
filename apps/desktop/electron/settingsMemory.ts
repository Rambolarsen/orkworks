import { mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";

import {
  DEFAULT_APPEARANCE_SETTINGS,
  normalizeAppearanceSettings,
  type AppearanceSettings,
} from "./appearance.ts";
import { type PeonSelection, type ProviderId, type ProviderCapacityState, type ProviderSettings, type ProviderSettingsEntry } from "./providerTypes.ts";

export {
  DEFAULT_APPEARANCE_SETTINGS,
  normalizeAppearanceSettings,
  type AppearanceSettings,
};
export type {
  AppearanceMode,
  AppearancePaletteId,
  ResolvedAppearance,
  ResolvedTheme,
} from "./appearance.ts";

export interface RetentionSettings {
  version: 2;
  autoArchiveAfterDays: number;
  autoArchiveActiveSessions: boolean;
  deleteArchivedAfterDays: number;
}

export interface DebugSettings {
  showSessionIds: boolean;
  rendererHealthLogMs: number;
}

export interface AppSettings {
  [key: string]: unknown;
  version: 1;
  apmExecutablePath?: string | null;
  desktopSessionNotifications?: boolean;
  appearance: AppearanceSettings;
  hotkeys: HotkeySettings;
  retention: RetentionSettings;
  debug: DebugSettings;
  providers: ProviderSettings;
}

// IPC projection includes main-owned defaults in addition to persisted settings.
export interface RendererSettings extends AppSettings {
  defaultHotkeys: HotkeySettings;
  settingsRecoveryRequired?: true;
  providerSettingsRestorePending?: true;
}

export interface HotkeySettings {
  newSession: string;
  toggleSessionsPanel: string;
  toggleDetailPanel: string;
  toggleTerminalPanel: string;
  toggleRecommendationsPanel: string;
  openReview: string | null;
  openChanges: string | null;
  toggleActionsPanel: string | null;
  nextAction: string | null;
  jumpToNextAttentionSession: string | null;
  resetLayout: string | null;
  jumpToSession: string | null;
}

export type HotkeyAction = keyof HotkeySettings;

export interface HotkeyDefinition {
  action: HotkeyAction;
  label: string;
  required: boolean;
  menuAction: "new-session" | "focus" | "reset-layout" | "jump-to-session" | "jump-to-next-attention-session";
  panelId?: string;
}

export type HotkeyValidationErrors = Partial<Record<HotkeyAction, string[]>>;

export type HotkeyValidationResult =
  | { ok: true; errors: HotkeyValidationErrors }
  | { ok: false; errors: HotkeyValidationErrors };

export const HOTKEY_DEFINITIONS: HotkeyDefinition[] = [
  { action: "newSession", label: "New Session", required: true, menuAction: "new-session" },
  {
    action: "toggleSessionsPanel",
    label: "Sessions Panel",
    required: true,
    menuAction: "focus",
    panelId: "sessions",
  },
  {
    action: "toggleDetailPanel",
    label: "Detail Panel",
    required: true,
    menuAction: "focus",
    panelId: "detail",
  },
  {
    action: "toggleTerminalPanel",
    label: "Terminal Panel",
    required: true,
    menuAction: "focus",
    panelId: "terminal",
  },
  {
    action: "toggleRecommendationsPanel",
    label: "Recommendations Panel",
    required: true,
    menuAction: "focus",
    panelId: "recommendations",
  },
  { action: "openReview", label: "Review", required: false, menuAction: "focus", panelId: "review" },
  { action: "openChanges", label: "Changes", required: false, menuAction: "focus", panelId: "changes" },
  { action: "toggleActionsPanel", label: "Actions", required: false, menuAction: "focus", panelId: "actions" },
  { action: "nextAction", label: "Next Action", required: false, menuAction: "focus", panelId: "next-action" },
  {
    action: "jumpToNextAttentionSession",
    label: "Jump to Next Attention Session",
    required: false,
    menuAction: "jump-to-next-attention-session",
  },
  { action: "resetLayout", label: "Reset Layout", required: false, menuAction: "reset-layout" },
  { action: "jumpToSession", label: "Jump to Session", required: false, menuAction: "jump-to-session" },
];

export const DEFAULT_HOTKEYS: HotkeySettings = {
  newSession: "CmdOrCtrl+N",
  toggleSessionsPanel: "CmdOrCtrl+Shift+S",
  toggleDetailPanel: "CmdOrCtrl+Shift+D",
  toggleTerminalPanel: "CmdOrCtrl+Shift+T",
  toggleRecommendationsPanel: "CmdOrCtrl+Shift+R",
  openReview: null,
  openChanges: null,
  toggleActionsPanel: null,
  nextAction: null,
  jumpToNextAttentionSession: null,
  resetLayout: null,
  jumpToSession: "CmdOrCtrl+P",
};

export const DEFAULT_RETENTION: RetentionSettings = {
  version: 2,
  autoArchiveAfterDays: 7,
  autoArchiveActiveSessions: true,
  deleteArchivedAfterDays: 30,
};

export const DEFAULT_DEBUG_SETTINGS: DebugSettings = {
  showSessionIds: false,
  rendererHealthLogMs: 0,
};

export interface ProviderDefinition {
  id: ProviderId;
  label: string;
  harnessId?: string;
  origin?: "builtin" | "override" | "custom" | "standalone";
}

const BUILTIN_PROVIDER_DEFINITIONS: ProviderDefinition[] = [
  { id: "opencode", label: "OpenCode", origin: "builtin" },
  { id: "claude-code", label: "Claude Code", origin: "builtin" },
  { id: "codex", label: "Codex", origin: "builtin" },
  { id: "aider", label: "Aider", origin: "builtin" },
  { id: "copilot", label: "Copilot", harnessId: "copilot", origin: "builtin" },
  { id: "ollama", label: "Ollama", origin: "standalone" },
];
const VALID_CAPACITY_STATES = new Set<ProviderCapacityState>(["healthy", "degraded", "capped", "unknown"]);

export const DEFAULT_PROVIDER_SETTINGS: ProviderSettings = {
  version: 2,
  revision: 0,
  peonSelection: null,
  peonModel: null,
  ollamaBaseUrl: "http://127.0.0.1:11434",
  providers: [
    { id: "opencode", model: null, enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
    { id: "claude-code", model: null, enabled: true, fallbackOrder: 1, defaultState: "unknown", overrideState: null },
    { id: "codex", model: null, enabled: true, fallbackOrder: 2, defaultState: "unknown", overrideState: null },
    { id: "aider", model: null, enabled: true, fallbackOrder: 3, defaultState: "unknown", overrideState: null },
    { id: "copilot", model: null, enabled: true, fallbackOrder: 4, defaultState: "unknown", overrideState: null },
    { id: "ollama", model: null, enabled: true, fallbackOrder: 5, defaultState: "unknown", overrideState: null },
  ],
};

export const DEFAULT_SETTINGS: AppSettings = {
  version: 1,
  apmExecutablePath: null,
  appearance: { ...DEFAULT_APPEARANCE_SETTINGS },
  hotkeys: { ...DEFAULT_HOTKEYS },
  retention: { ...DEFAULT_RETENTION },
  debug: { ...DEFAULT_DEBUG_SETTINGS },
  providers: { ...DEFAULT_PROVIDER_SETTINGS, providers: DEFAULT_PROVIDER_SETTINGS.providers.map((p) => ({ ...p })) },
};

const fileName = "settings.json";
const modifierOrder = [
  "CommandOrControl",
  "Command",
  "Control",
  "Alt",
  "AltGr",
  "Shift",
  "Super",
  "Meta",
];
const canonicalModifierNames = new Map([
  ["Command", "Command"],
  ["Cmd", "Command"],
  ["Control", "Control"],
  ["Ctrl", "Control"],
  ["CommandOrControl", "CommandOrControl"],
  ["CmdOrCtrl", "CommandOrControl"],
  ["Alt", "Alt"],
  ["Option", "Alt"],
  ["AltGr", "AltGr"],
  ["Shift", "Shift"],
  ["Super", "Super"],
  ["Meta", "Meta"],
]);
const modifierNames = new Set([
  "Command",
  "Cmd",
  "Control",
  "Ctrl",
  "CommandOrControl",
  "CmdOrCtrl",
  "Alt",
  "Option",
  "AltGr",
  "Shift",
  "Super",
  "Meta",
]);
const namedKeys = new Set([
  "Plus",
  "Space",
  "Tab",
  "Capslock",
  "Numlock",
  "Scrolllock",
  "Backspace",
  "Delete",
  "Insert",
  "Return",
  "Enter",
  "Up",
  "Down",
  "Left",
  "Right",
  "Home",
  "End",
  "PageUp",
  "PageDown",
  "Escape",
  "Esc",
  "VolumeUp",
  "VolumeDown",
  "VolumeMute",
  "MediaNextTrack",
  "MediaPreviousTrack",
  "MediaStop",
  "MediaPlayPause",
  "PrintScreen",
]);

export function settingsPath(userDataPath: string): string {
  return join(userDataPath, fileName);
}

export function normalizeSettings(value: unknown): AppSettings {
  return normalizeSettingsWithDefinitions(value);
}

function normalizeSettingsWithDefinitions(
  value: unknown,
  definitions?: readonly ProviderDefinition[],
): AppSettings {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return defaultSettings();
  }
  const { desktopSessionNotifications, settingsRecoveryRequired: _settingsRecoveryRequired, providerSettingsRestorePending: _providerSettingsRestorePending, ...parsed } = value as Record<string, unknown>;
  return {
    ...parsed,
    ...(desktopSessionNotifications === true ? { desktopSessionNotifications: true } : {}),
    version: 1,
    apmExecutablePath: typeof parsed.apmExecutablePath === "string" && parsed.apmExecutablePath.length <= 4096 && !/[\x00-\x1f]/.test(parsed.apmExecutablePath) && isAbsolute(parsed.apmExecutablePath) ? parsed.apmExecutablePath : null,
    appearance: normalizeAppearanceSettings(parsed.appearance),
    hotkeys: normalizeHotkeys(parsed.hotkeys),
    retention: normalizeRetention(parsed.retention),
    debug: normalizeDebugSettings(parsed.debug),
    providers: normalizeProviderSettings(parsed.providers, definitions),
  };
}

export function providerDefinitionsForStoredSettings(value: unknown): ProviderDefinition[] {
  const raw = value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : {};
  const entries = Array.isArray(raw.providers) ? raw.providers : [];
  const knownIds = new Set(BUILTIN_PROVIDER_DEFINITIONS.map((definition) => definition.id));
  const stored = entries.flatMap((entry): ProviderDefinition[] => {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) return [];
    const id = (entry as Record<string, unknown>).id;
    const rawEntry = entry as Record<string, unknown>;
    if (!isProviderId(id) || knownIds.has(id) || typeof rawEntry.harnessId !== "string") return [];
    knownIds.add(id);
    return [{
      id,
      label: id,
      harnessId: rawEntry.harnessId,
      ...(rawEntry.origin === "builtin" || rawEntry.origin === "override" || rawEntry.origin === "custom" || rawEntry.origin === "standalone"
        ? { origin: rawEntry.origin }
        : {}),
    }];
  });
  return [...BUILTIN_PROVIDER_DEFINITIONS, ...stored];
}

export function normalizeDebugSettings(value: unknown): DebugSettings {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return { ...DEFAULT_DEBUG_SETTINGS };
  }
  const raw = value as Record<string, unknown>;
  const showSessionIds =
    typeof raw.showSessionIds === "boolean"
      ? raw.showSessionIds
      : DEFAULT_DEBUG_SETTINGS.showSessionIds;
  const rendererHealthLogMs =
    typeof raw.rendererHealthLogMs === "number" && Number.isFinite(raw.rendererHealthLogMs) && raw.rendererHealthLogMs >= 0
      ? Math.floor(raw.rendererHealthLogMs)
      : DEFAULT_DEBUG_SETTINGS.rendererHealthLogMs;
  return { showSessionIds, rendererHealthLogMs };
}

function buildDefaultProviderEntry(
  definition: ProviderDefinition,
  defaultEntry: ProviderSettingsEntry | undefined,
  fallbackOrder: number,
): ProviderSettingsEntry {
  return {
    id: definition.id,
    ...(defaultEntry === undefined && definition.harnessId ? { harnessId: definition.harnessId } : {}),
    ...(defaultEntry === undefined && definition.origin ? { origin: definition.origin } : {}),
    model: null,
    enabled: defaultEntry?.enabled ?? true,
    fallbackOrder: defaultEntry?.fallbackOrder ?? fallbackOrder,
    defaultState: defaultEntry?.defaultState ?? "unknown",
    overrideState: null,
  };
}

function normalizeProviderRevision(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.max(0, Math.trunc(value))
    : DEFAULT_PROVIDER_SETTINGS.revision;
}

export function normalizeProviderSettings(
  value: unknown,
  definitions?: readonly ProviderDefinition[],
): ProviderSettings {
  const raw = value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
  const entries = Array.isArray(raw.providers) ? raw.providers : [];
  const definitionList = definitions ?? BUILTIN_PROVIDER_DEFINITIONS;
  const definitionsById = new Map<ProviderId, ProviderDefinition>(
    definitionList.filter((definition) => isProviderId(definition.id)).map((definition) => [definition.id, definition]),
  );
  const defaultEntriesById = new Map(DEFAULT_PROVIDER_SETTINGS.providers.map((entry) => [entry.id, entry]));
  const normalizedById = new Map<ProviderId, ProviderSettingsEntry>();

  for (const entry of entries) {
    if (!entry || typeof entry !== "object") continue;
    const candidate = normalizeProviderEntry(entry as Record<string, unknown>, definitionsById, defaultEntriesById);
    if (candidate) normalizedById.set(candidate.id, candidate);
  }

  let nextFallbackOrder = Array.from(normalizedById.values())
    .map((entry) => entry.fallbackOrder)
    .reduce((max, order) => Math.max(max, order), -1) + 1;
  for (const definition of definitionsById.values()) {
    if (normalizedById.has(definition.id)) continue;
    const defaultEntry = defaultEntriesById.get(definition.id);
    const fallbackOrder = defaultEntry?.fallbackOrder ?? nextFallbackOrder++;
    normalizedById.set(definition.id, buildDefaultProviderEntry(definition, defaultEntry, fallbackOrder));
  }

  const providers = Array.from(normalizedById.values())
    .sort((a, b) => a.fallbackOrder - b.fallbackOrder || a.id.localeCompare(b.id))
    .map((entry, index) => ({ ...entry, fallbackOrder: index }));

  return {
    version: 2,
    revision: normalizeProviderRevision(raw.revision),
    peonSelection: normalizePeonSelection(raw, normalizedById),
    peonModel: normalizePeonModel(raw),
    ollamaBaseUrl: normalizeOllamaBaseUrl(raw),
    providers,
  };
}

function normalizePeonSelection(
  raw: Record<string, unknown>,
  entries: Map<ProviderId, ProviderSettingsEntry>,
): PeonSelection | null {
  const candidate = raw.peonSelection;
  if (candidate && typeof candidate === "object" && !Array.isArray(candidate)) {
    const selection = candidate as Record<string, unknown>;
    if (!isProviderId(selection.provider) || !entries.has(selection.provider)) return null;
    return normalizedSelection(selection.provider, selection.model, selection.ollamaBaseUrl, selection.reasoningEffort);
  }

  if (raw.version === 2) return null;

  const modeled = Array.from(entries.values()).filter((entry) => entry.model !== null);
  if (modeled.length !== 1) return null;
  const entry = modeled[0];
  return normalizedSelection(entry.id, entry.model, raw.ollamaBaseUrl, null);
}

function normalizedSelection(provider: unknown, model: unknown, ollamaBaseUrl: unknown, reasoningEffort: unknown): PeonSelection | null {
  if (!isProviderId(provider)) return null;
  const normalizedModel = typeof model === "string" ? model.trim() : "";
  const normalizedEffort = typeof reasoningEffort === "string" && reasoningEffort.trim()
    ? reasoningEffort.trim()
    : null;
  if (!normalizedModel && provider !== "codex") return null;
  if (provider !== "ollama") {
    return {
      provider: provider as ProviderId,
      model: normalizedModel,
      ...(normalizedEffort ? { reasoningEffort: normalizedEffort } : {}),
    };
  }
  if (!normalizedModel) return null;
  const normalizedUrl = ollamaBaseUrl == null
    ? DEFAULT_PROVIDER_SETTINGS.ollamaBaseUrl
    : parseOllamaBaseUrl(ollamaBaseUrl);
  if (!normalizedUrl) return null;
  return { provider: "ollama", model: normalizedModel, ollamaBaseUrl: normalizedUrl };
}

function normalizeOllamaBaseUrl(raw: Record<string, unknown>): string {
  return normalizeOllamaBaseUrlValue(raw.ollamaBaseUrl);
}

function normalizeOllamaBaseUrlValue(value: unknown): string {
  return parseOllamaBaseUrl(value) ?? DEFAULT_PROVIDER_SETTINGS.ollamaBaseUrl;
}

function stripTrailingSlashes(text: string): string {
  let end = text.length;
  while (end > 0 && text.codePointAt(end - 1) === 47) {
    end -= 1;
  }
  return text.slice(0, end);
}

function parseOllamaBaseUrl(value: unknown): string | null {
  if (typeof value !== "string") return null;
  try {
    const parsed = new URL(stripTrailingSlashes(value.trim()));
    if (!(parsed.protocol === "http:" || parsed.protocol === "https:")
      || parsed.username
      || parsed.password
      || parsed.pathname !== "/"
      || parsed.search
      || parsed.hash) return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

function normalizePeonModel(raw: Record<string, unknown>): string | null {
  const top = raw.peonModel ?? raw.defaultPeonModel;
  if (typeof top === "string" && top) return top;

  const entries = Array.isArray(raw.providers) ? raw.providers : [];
  for (const entry of entries) {
    if (entry && typeof entry === "object") {
      const v = (entry as Record<string, unknown>).peonModel;
      if (typeof v === "string" && v) return v;
    }
  }

  return null;
}

function normalizeProviderEntry(
  raw: Record<string, unknown>,
  definitionsById: Map<ProviderId, ProviderDefinition>,
  defaultEntriesById: Map<ProviderId, ProviderSettingsEntry>,
): ProviderSettingsEntry | null {
  const id = raw.id;
  if (!isProviderId(id) || !definitionsById.has(id)) return null;
  const defaultEntry = defaultEntriesById.get(id);
  const model = typeof raw.model === "string" ? raw.model.trim() || null : null;
  return {
    id,
    ...(definitionsById.get(id)?.harnessId && !defaultEntriesById.has(id) ? { harnessId: definitionsById.get(id)!.harnessId } : {}),
    ...(definitionsById.get(id)?.origin && !defaultEntriesById.has(id) ? { origin: definitionsById.get(id)!.origin } : {}),
    model,
    enabled: typeof raw.enabled === "boolean" ? raw.enabled : defaultEntry?.enabled ?? true,
    fallbackOrder: clampInt(raw.fallbackOrder, 0, Number.MAX_SAFE_INTEGER, defaultEntry?.fallbackOrder ?? Number.MAX_SAFE_INTEGER),
    defaultState: VALID_CAPACITY_STATES.has(raw.defaultState as ProviderCapacityState)
      ? (raw.defaultState as ProviderCapacityState)
      : "unknown",
    overrideState:
      raw.overrideState !== null && VALID_CAPACITY_STATES.has(raw.overrideState as ProviderCapacityState)
        ? (raw.overrideState as ProviderCapacityState)
        : null,
  };
}

function isProviderId(value: unknown): value is ProviderId {
  return typeof value === "string" && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(value);
}

export function normalizeRetention(value: unknown): RetentionSettings {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return { ...DEFAULT_RETENTION };
  }
  const raw = value as Record<string, unknown>;
  const hasV2Shape =
    raw.version === 2
    || "autoArchiveAfterDays" in raw
    || "autoArchiveActiveSessions" in raw
    || "deleteArchivedAfterDays" in raw;
  if (!hasV2Shape) {
    // Migrate legacy { maxSessions, maxAgeDays } settings to staged v2 defaults,
    // preserving an explicit maxAgeDays > 0 as deleteArchivedAfterDays (ADR 0124).
    const legacyMaxAgeDays = clampInt(raw.maxAgeDays, 0, 999, 0);
    return {
      version: 2,
      autoArchiveAfterDays: DEFAULT_RETENTION.autoArchiveAfterDays,
      autoArchiveActiveSessions: DEFAULT_RETENTION.autoArchiveActiveSessions,
      deleteArchivedAfterDays:
        legacyMaxAgeDays > 0 ? legacyMaxAgeDays : DEFAULT_RETENTION.deleteArchivedAfterDays,
    };
  }
  return {
    version: 2,
    autoArchiveAfterDays: clampInt(
      raw.autoArchiveAfterDays,
      0,
      999,
      DEFAULT_RETENTION.autoArchiveAfterDays,
    ),
    autoArchiveActiveSessions:
      typeof raw.autoArchiveActiveSessions === "boolean"
        ? raw.autoArchiveActiveSessions
        : DEFAULT_RETENTION.autoArchiveActiveSessions,
    deleteArchivedAfterDays: clampInt(
      raw.deleteArchivedAfterDays,
      0,
      999,
      DEFAULT_RETENTION.deleteArchivedAfterDays,
    ),
  };
}

function clampInt(v: unknown, min: number, max: number, fallback: number): number {
  if (typeof v !== "number" || !Number.isFinite(v)) return fallback;
  return Math.max(min, Math.min(max, Math.round(v)));
}

export function settingsWithHotkeys(baseSettings: AppSettings, hotkeys: unknown): AppSettings {
  return {
    ...baseSettings,
    version: 1,
    hotkeys: hotkeysForSave(hotkeys),
  };
}

export function normalizeHotkeys(value: unknown): HotkeySettings {
  const source = value && typeof value === "object" ? (value as Partial<HotkeySettings>) : {};
  const savedJumpShortcut = source.jumpToSession;
  const jumpDefault = DEFAULT_HOTKEYS.jumpToSession!;
  const canonicalJumpDefault = canonicalAccelerator(jumpDefault);
  const useJumpDefault = savedJumpShortcut === undefined && !Object.entries(source).some(
    ([action, shortcut]) => action !== "jumpToSession" && typeof shortcut === "string"
      && canonicalAccelerator(shortcut) === canonicalJumpDefault,
  );
  const hotkeys: HotkeySettings = {
    newSession: hotkeyOrDefault(source.newSession, DEFAULT_HOTKEYS.newSession),
    toggleSessionsPanel: hotkeyOrDefault(source.toggleSessionsPanel, DEFAULT_HOTKEYS.toggleSessionsPanel),
    toggleDetailPanel: hotkeyOrDefault(source.toggleDetailPanel, DEFAULT_HOTKEYS.toggleDetailPanel),
    toggleTerminalPanel: hotkeyOrDefault(source.toggleTerminalPanel, DEFAULT_HOTKEYS.toggleTerminalPanel),
    toggleRecommendationsPanel: hotkeyOrDefault(
      source.toggleRecommendationsPanel,
      DEFAULT_HOTKEYS.toggleRecommendationsPanel,
    ),
    openReview: optionalHotkeyOrNull(source.openReview),
    openChanges: optionalHotkeyOrNull(source.openChanges),
    toggleActionsPanel: optionalHotkeyOrNull(source.toggleActionsPanel),
    nextAction: optionalHotkeyOrNull(source.nextAction),
    jumpToNextAttentionSession: optionalHotkeyOrNull(source.jumpToNextAttentionSession),
    resetLayout: optionalHotkeyOrNull(source.resetLayout),
    jumpToSession: useJumpDefault ? jumpDefault : optionalHotkeyOrNull(savedJumpShortcut),
  };
  return sanitizeDuplicateHotkeys(hotkeys);
}

export function readSettings(userDataPath: string): AppSettings {
  return readSettingsWithMigration(userDataPath).settings;
}

export interface SettingsLoad {
  settings: AppSettings;
  migrated: boolean;
  source: "primary" | "backup" | "defaults";
}

// Loading is read-only. In particular, never copy a backup over a damaged or
// missing primary: its provenance must survive process exit until denial.
export function readSettingsWithMigration(userDataPath: string): SettingsLoad {
  const path = settingsPath(userDataPath);
  const readCandidate = (candidate: string, source: "primary" | "backup"): SettingsLoad | null => {
    try {
      const raw: unknown = JSON.parse(readFileSync(candidate, "utf8"));
      if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
      const record = raw as Record<string, unknown>;
      const migrated = migrateRawProviderSettings(raw);
      const rawProviders = (migrated.value as Record<string, unknown>).providers;
      const settings = normalizeSettingsWithDefinitions(
        migrated.value,
        providerDefinitionsForStoredSettings(rawProviders),
      );
      return {
        settings,
        migrated: migrated.migrated || !jsonValuesEqual(settings, recordWithAdditiveOptionalHotkeys(record)),
        source,
      };
    } catch {
      return null;
    }
  };
  return readCandidate(path, "primary") ?? readCandidate(`${path}.backup`, "backup")
    ?? { settings: defaultSettings(), migrated: false, source: "defaults" };
}

export const SETTINGS_RECOVERY_REQUIRED =
  "Settings recovery requires durable Peon revocation. Open a workspace, inspect provider authority, and retry recovery.";

// The main-process settings queue serializes callers of this owner. It
// deliberately has no independent on-disk marker: we leave the uncommitted
// source in place across failure/restart.
export function createSettingsRecovery(
  userDataPath: string,
  persist: (path: string, settings: AppSettings) => void = writeSettings,
) {
  let recoveryPending = false;
  function inspect(): SettingsLoad {
    const loaded = readSettingsWithMigration(userDataPath);
    if (loaded.source !== "primary" || loaded.migrated) recoveryPending = true;
    return loaded;
  }
  function pending(): boolean {
    inspect();
    return recoveryPending;
  }
  function assertWritable(): void {
    if (pending()) throw new Error(SETTINGS_RECOVERY_REQUIRED);
  }
  return {
    read: () => inspect().settings,
    pending,
    assertWritable,
    write(settings: AppSettings): void {
      assertWritable();
      persist(userDataPath, settings);
    },
    async recover(revoke: () => Promise<void>, assertCurrent: () => void): Promise<AppSettings> {
      assertCurrent();
      const observed = inspect();
      if (!recoveryPending) return observed.settings;
      await revoke();
      assertCurrent();
      const current = inspect();
      if (!jsonValuesEqual(observed, current)) {
        throw new Error("Settings changed during recovery. Retry recovery.");
      }
      assertCurrent();
      persist(userDataPath, current.settings);
      recoveryPending = false;
      return current.settings;
    },
  };
}

export function writeSettings(userDataPath: string, settings: AppSettings): void {
  mkdirSync(userDataPath, { recursive: true });
  const target = settingsPath(userDataPath);
  const temporaryDirectory = mkdtempSync(join(userDataPath, ".settings-"));
  const temporary = join(temporaryDirectory, fileName);
  try {
    writeFileSync(
      temporary,
      `${JSON.stringify(normalizeSettingsWithDefinitions(
        settings,
        providerDefinitionsForStoredSettings(settings.providers),
      ), null, 2)}\n`,
    );
    // Windows may briefly reject replacement while another process holds
    // the file. Retry the atomic rename, never copy over the live record
    // or share a backup pathname with concurrent writers.
    const deadline = performance.now() + 500;
    for (let attempt = 1; ; attempt += 1) {
      try {
        renameSync(temporary, target);
        break;
      } catch (error) {
        const code = error && typeof error === "object" && "code" in error
          ? (error as NodeJS.ErrnoException).code : undefined;
        const remaining = deadline - performance.now();
        if (process.platform !== "win32" || attempt >= 50 || remaining <= 0
          || !["EEXIST", "EPERM", "EBUSY"].includes(code ?? "")) throw error;
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, Math.min(10, remaining));
      }
    }
  } finally {
    rmSync(temporaryDirectory, { recursive: true, force: true });
  }
}

export function settingsWithPeonSelection(baseSettings: AppSettings, selection: PeonSelection): AppSettings {
  const providers = normalizeProviderSettings({
    ...baseSettings.providers,
    version: 2,
    revision: baseSettings.providers.revision + 1,
    peonSelection: selection,
  }, providerDefinitionsForStoredSettings(baseSettings.providers));
  if (!providers.peonSelection) throw new Error("Invalid Peon provider selection.");
  return { ...baseSettings, version: 1, providers };
}

export { peonSelectionMatchesAppliedState, type PeonAppliedState } from "./providerTypes.ts";
export type { PeonSelection };

function migrateRawProviderSettings(value: unknown): { value: unknown; migrated: boolean } {
  if (!value || typeof value !== "object" || Array.isArray(value)) return { value, migrated: false };
  const root = value as Record<string, unknown>;
  const providersValue = root.providers;
  if (!providersValue || typeof providersValue !== "object" || Array.isArray(providersValue)) {
    return { value, migrated: false };
  }
  const providerSettings = providersValue as Record<string, unknown>;
  if (!Array.isArray(providerSettings.providers)) return { value, migrated: false };

  const hasCanonicalCopilot = providerSettings.providers.some(
    (entry) => entry && typeof entry === "object" && !Array.isArray(entry) && (entry as Record<string, unknown>).id === "copilot",
  );
  let migrated = providerSettings.version !== 2;
  let migratedLegacyCopilot = false;
  const providers = providerSettings.providers.flatMap((entry) => {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) return [entry];
    const raw = entry as Record<string, unknown>;
    if (raw.id === "gh-copilot") {
      migrated = true;
      if (hasCanonicalCopilot || migratedLegacyCopilot) return [];
      migratedLegacyCopilot = true;
      return [{ ...raw, id: "copilot" }];
    }
    if (raw.id === "gemini") {
      migrated = true;
      return [];
    }
    return [entry];
  });

  const nextProviderSettings: Record<string, unknown> = { ...providerSettings, version: 2 };
  if (providerSettings.version !== 2 && !nextProviderSettings.peonSelection) {
    const modeled = providers
      .map((entry) => (entry && typeof entry === "object" && !Array.isArray(entry) ? entry as Record<string, unknown> : null))
      .filter((entry): entry is Record<string, unknown> => entry !== null && isProviderId(entry.id) && typeof entry.model === "string" && entry.model.trim().length > 0);
    if (modeled.length === 1) {
      const entry = modeled[0];
      nextProviderSettings.peonSelection = {
        provider: entry.id,
        model: (entry.model as string).trim(),
        ...(entry.id === "ollama" ? { ollamaBaseUrl: providerSettings.ollamaBaseUrl } : {}),
      };
    } else {
      nextProviderSettings.peonSelection = null;
    }
  }

  if (!migrated && JSON.stringify(nextProviderSettings) === JSON.stringify(providerSettings)) return { value, migrated: false };
  return {
    value: { ...root, providers: { ...nextProviderSettings, providers } },
    migrated: true,
  };
}

const ADDITIVE_OPTIONAL_HOTKEY_KEYS = [
  "openReview",
  "openChanges",
  "toggleActionsPanel",
  "nextAction",
  "jumpToNextAttentionSession",
] as const;

function recordWithAdditiveOptionalHotkeys(record: Record<string, unknown>): Record<string, unknown> {
  const rawHotkeys = record.hotkeys;
  if (!rawHotkeys || typeof rawHotkeys !== "object" || Array.isArray(rawHotkeys)) {
    return record;
  }
  const hotkeysRecord = rawHotkeys as Record<string, unknown>;
  let patchedHotkeys: Record<string, unknown> | null = null;
  for (const key of ADDITIVE_OPTIONAL_HOTKEY_KEYS) {
    if (!Object.hasOwn(hotkeysRecord, key)) {
      patchedHotkeys ??= { ...hotkeysRecord };
      patchedHotkeys[key] = null;
    }
  }
  return patchedHotkeys ? { ...record, hotkeys: patchedHotkeys } : record;
}

function jsonValuesEqual(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (Array.isArray(left) && Array.isArray(right)) {
    return left.length === right.length && left.every((value, index) => jsonValuesEqual(value, right[index]));
  }
  if (left && typeof left === "object" && right && typeof right === "object") {
    const leftRecord = left as Record<string, unknown>;
    const rightRecord = right as Record<string, unknown>;
    const leftKeys = Object.keys(leftRecord);
    const rightKeys = Object.keys(rightRecord);
    return leftKeys.length === rightKeys.length
      && leftKeys.every((key) => Object.hasOwn(rightRecord, key) && jsonValuesEqual(leftRecord[key], rightRecord[key]));
  }
  return false;
}

export function validateHotkeys(
  hotkeys: HotkeySettings,
  platform: NodeJS.Platform = process.platform,
): HotkeyValidationResult {
  const errors: HotkeyValidationErrors = {};
  const seen = new Map<string, HotkeyDefinition>();

  for (const definition of HOTKEY_DEFINITIONS) {
    const value = hotkeys[definition.action];
    const trimmed = typeof value === "string" ? value.trim() : "";

    if (!trimmed) {
      if (definition.required) addError(errors, definition.action, "Shortcut is required.");
      continue;
    }

    const syntaxError = acceleratorSyntaxError(trimmed);
    if (syntaxError) {
      addError(errors, definition.action, syntaxError);
      continue;
    }

    const key = canonicalAccelerator(trimmed);
    const reservedError = reservedAcceleratorError(key, platform);
    if (reservedError) {
      addError(errors, definition.action, reservedError);
      continue;
    }

    const duplicate = seen.get(key);
    if (duplicate) {
      addError(errors, definition.action, `Duplicate shortcut also used by ${duplicate.label}.`);
    } else {
      seen.set(key, definition);
    }
  }

  return Object.keys(errors).length === 0 ? { ok: true, errors } : { ok: false, errors };
}

function defaultSettings(): AppSettings {
  return {
    version: 1,
    apmExecutablePath: null,
    appearance: { ...DEFAULT_APPEARANCE_SETTINGS },
    hotkeys: { ...DEFAULT_HOTKEYS },
    retention: { ...DEFAULT_RETENTION },
    debug: { ...DEFAULT_DEBUG_SETTINGS },
    providers: { ...DEFAULT_PROVIDER_SETTINGS, providers: DEFAULT_PROVIDER_SETTINGS.providers.map((p) => ({ ...p })) },
  };
}

function hotkeyOrDefault(value: unknown, fallback: string): string {
  return optionalHotkeyOrNull(value) ?? fallback;
}

function optionalHotkeyOrNull(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  return acceleratorSyntaxError(trimmed) ? null : trimmed;
}

function hotkeysForSave(value: unknown): HotkeySettings {
  const source = value && typeof value === "object" && !Array.isArray(value) ? (value as Partial<HotkeySettings>) : {};
  return {
    newSession: trimHotkeyForSave(source.newSession),
    toggleSessionsPanel: trimHotkeyForSave(source.toggleSessionsPanel),
    toggleDetailPanel: trimHotkeyForSave(source.toggleDetailPanel),
    toggleTerminalPanel: trimHotkeyForSave(source.toggleTerminalPanel),
    toggleRecommendationsPanel: trimHotkeyForSave(source.toggleRecommendationsPanel),
    openReview: trimHotkeyForSave(source.openReview) || null,
    openChanges: trimHotkeyForSave(source.openChanges) || null,
    toggleActionsPanel: trimHotkeyForSave(source.toggleActionsPanel) || null,
    nextAction: trimHotkeyForSave(source.nextAction) || null,
    jumpToNextAttentionSession: trimHotkeyForSave(source.jumpToNextAttentionSession) || null,
    resetLayout: trimHotkeyForSave(source.resetLayout) || null,
    jumpToSession: trimHotkeyForSave(source.jumpToSession) || null,
  };
}

function trimHotkeyForSave(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function sanitizeDuplicateHotkeys(hotkeys: HotkeySettings): HotkeySettings {
  const next = { ...hotkeys };
  const groups = new Map<string, HotkeyAction[]>();

  for (const definition of HOTKEY_DEFINITIONS) {
    const value = next[definition.action];
    if (!value) continue;
    const key = canonicalAccelerator(value);
    groups.set(key, [...(groups.get(key) ?? []), definition.action]);
  }

  for (const actions of groups.values()) {
    if (actions.length <= 1) continue;
    for (const action of actions) {
      resetHotkeyToDefault(next, action);
    }
  }

  return next;
}

function resetHotkeyToDefault<Action extends HotkeyAction>(hotkeys: HotkeySettings, action: Action): void {
  hotkeys[action] = DEFAULT_HOTKEYS[action];
}

function addError(errors: HotkeyValidationErrors, action: HotkeyAction, message: string): void {
  errors[action] = [...(errors[action] ?? []), message];
}

function acceleratorSyntaxError(accelerator: string): string | null {
  const rawParts = accelerator.split("+").map((part) => part.trim());
  const hasEmptyMiddleSegment = rawParts.slice(0, -1).some((part) => part.length === 0);
  if (hasEmptyMiddleSegment) return "Shortcut has invalid separator syntax.";
  if (
    rawParts.length > 1 &&
    rawParts.at(-1) === "" &&
    rawParts.slice(0, -1).some((part) => !modifierNames.has(part))
  ) {
    return "Shortcut has invalid separator syntax.";
  }

  const parts = rawParts.filter(Boolean);
  if (parts.length === 0) return "Shortcut is required.";

  const seenModifiers = new Set<string>();
  for (const part of parts) {
    if (!modifierNames.has(part)) continue;
    const canonicalModifier = canonicalModifierNames.get(part) ?? part;
    if (seenModifiers.has(canonicalModifier)) {
      return `Shortcut contains duplicate modifier "${part}".`;
    }
    seenModifiers.add(canonicalModifier);
  }

  const keyParts = parts.filter((part) => !modifierNames.has(part));
  if (keyParts.length === 0) return "Shortcut must include a non-modifier key.";
  if (keyParts.length > 1) return "Shortcut must contain only one non-modifier key.";
  if (seenModifiers.size === 0 && !isFunctionKey(keyParts[0])) return "Shortcut must include a modifier.";

  return isSupportedKey(keyParts[0]) ? null : `Unsupported key "${keyParts[0]}".`;
}

function canonicalAccelerator(accelerator: string): string {
  const parts = accelerator
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
  const modifiers = parts
    .filter((part) => modifierNames.has(part))
    .map((part) => canonicalModifierNames.get(part) ?? part)
    .sort((a, b) => modifierOrder.indexOf(a) - modifierOrder.indexOf(b));
  const key = parts.find((part) => !modifierNames.has(part)) ?? "";

  return [...modifiers, key].join("+").toLowerCase();
}

const RESERVED_OS_ACCELERATORS = new Set([
  "commandorcontrol+c",
  "commandorcontrol+v",
  "commandorcontrol+x",
  "commandorcontrol+a",
  "commandorcontrol+z",
  "commandorcontrol+shift+z",
  "commandorcontrol+y",
  "commandorcontrol+q",
  "commandorcontrol+w",
  "commandorcontrol+m",
  "commandorcontrol+h",
  "commandorcontrol+r",
  "commandorcontrol+0",
  "command+c",
  "command+v",
  "command+x",
  "command+a",
  "command+z",
  "command+shift+z",
  "command+q",
  "command+w",
  "command+m",
  "command+h",
  "command+r",
  "command+0",
]);

const NATIVE_TERMINAL_ACCELERATORS = new Set([
  "control+c",
  "control+d",
  "control+z",
  "control+l",
  "control+r",
  "control+a",
  "control+e",
  "control+k",
  "control+u",
  "control+w",
]);

function effectivePlatformAccelerator(canonical: string, platform: NodeJS.Platform): string {
  const parts = canonical.split("+");
  const key = parts.at(-1) ?? "";
  const effectivePrimary = platform === "darwin" ? "command" : "control";
  const modifiers = Array.from(
    new Set(parts.slice(0, -1).map((part) => (part === "commandorcontrol" ? effectivePrimary : part))),
  );
  return [...modifiers, key].join("+");
}

function reservedAcceleratorError(canonical: string, platform: NodeJS.Platform): string | null {
  const effective = effectivePlatformAccelerator(canonical, platform);
  if (RESERVED_OS_ACCELERATORS.has(canonical) || RESERVED_OS_ACCELERATORS.has(effective)) {
    return "Shortcut is reserved by the OS or application menu.";
  }
  if (NATIVE_TERMINAL_ACCELERATORS.has(canonical) || NATIVE_TERMINAL_ACCELERATORS.has(effective)) {
    return "Shortcut conflicts with a native terminal control chord.";
  }
  return null;
}

function isSupportedKey(key: string): boolean {
  if (/^[A-Z0-9]$/.test(key)) return true;
  if (isFunctionKey(key)) return true;
  return namedKeys.has(key);
}

function isFunctionKey(key: string): boolean {
  return /^F([1-9]|1\d|2[0-4])$/.test(key);
}
