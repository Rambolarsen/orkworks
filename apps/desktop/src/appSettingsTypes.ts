import type { ProviderSettings } from "./providerTypes.ts";

export interface RetentionSettings {
  version: 2;
  autoArchiveAfterDays: number;
  autoArchiveActiveSessions: boolean;
  deleteArchivedAfterDays: number;
}

export type AppearanceMode = "system" | "light" | "dark";

export type AppearancePaletteId =
  | "phosphor"
  | "primer"
  | "tokyo-night"
  | "nord"
  | "gruvbox"
  | "catppuccin"
  | "dracula"
  | "high-contrast";

export type ResolvedTheme = "dark" | "light";

export interface AppearanceSettings {
  mode: AppearanceMode;
  palette: AppearancePaletteId;
  terminalFollowsLightMode: boolean;
}

export interface ResolvedAppearance extends AppearanceSettings {
  resolvedTheme: ResolvedTheme;
}

export interface DebugSettings {
  showSessionIds: boolean;
  rendererHealthLogMs: number;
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

export interface AppSettings {
  [key: string]: unknown;
  version: 1;
  apmExecutablePath?: string | null;
  desktopSessionNotifications?: boolean;
  appearance: AppearanceSettings;
  hotkeys: HotkeySettings;
  defaultHotkeys: HotkeySettings;
  settingsRecoveryRequired?: true;
  providerSettingsRestorePending?: true;
  peonSelectionRestoring?: true;
  retention: RetentionSettings;
  debug: DebugSettings;
  providers: ProviderSettings;
}

export type SaveHotkeysResult =
  | { ok: true; settings: AppSettings }
  | { ok: false; errors: Partial<Record<keyof HotkeySettings, string[]>> };
