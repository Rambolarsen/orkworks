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

export interface WindowChromeColors {
  backgroundColor: string;
  titleBarColor: string;
  borderColor: string;
  symbolColor: string;
}

export const APPEARANCE_MODES: readonly AppearanceMode[] = ["system", "light", "dark"];

export const APPEARANCE_PALETTES: readonly AppearancePaletteId[] = [
  "phosphor",
  "primer",
  "tokyo-night",
  "nord",
  "gruvbox",
  "catppuccin",
  "dracula",
  "high-contrast",
];

export const DEFAULT_APPEARANCE_SETTINGS: AppearanceSettings = {
  mode: "dark",
  palette: "phosphor",
  terminalFollowsLightMode: false,
};

const VALID_MODES = new Set<string>(APPEARANCE_MODES);
const VALID_PALETTES = new Set<string>(APPEARANCE_PALETTES);

const CHROME_COLORS: Record<AppearancePaletteId, Record<ResolvedTheme, WindowChromeColors>> = {
  phosphor: {
    dark: { backgroundColor: "#0c0d10", titleBarColor: "#0c0d10", borderColor: "#2e333d", symbolColor: "#eceef1" },
    light: { backgroundColor: "#ffffff", titleBarColor: "#f1f3f5", borderColor: "#cfd5dd", symbolColor: "#15181c" },
  },
  primer: {
    dark: { backgroundColor: "#0d1117", titleBarColor: "#010409", borderColor: "#30363d", symbolColor: "#e6edf3" },
    light: { backgroundColor: "#ffffff", titleBarColor: "#f6f8fa", borderColor: "#d0d7de", symbolColor: "#1f2328" },
  },
  "tokyo-night": {
    dark: { backgroundColor: "#16161e", titleBarColor: "#13131a", borderColor: "#3b4261", symbolColor: "#c0caf5" },
    light: { backgroundColor: "#e1e2e7", titleBarColor: "#d5d6db", borderColor: "#b4b6c2", symbolColor: "#343b58" },
  },
  nord: {
    dark: { backgroundColor: "#242933", titleBarColor: "#1f242d", borderColor: "#4c566a", symbolColor: "#eceff4" },
    light: { backgroundColor: "#eceff4", titleBarColor: "#e5e9f0", borderColor: "#c2cbd9", symbolColor: "#2e3440" },
  },
  gruvbox: {
    dark: { backgroundColor: "#1d2021", titleBarColor: "#17191a", borderColor: "#504945", symbolColor: "#ebdbb2" },
    light: { backgroundColor: "#fbf1c7", titleBarColor: "#ebdbb2", borderColor: "#cbb994", symbolColor: "#3c3836" },
  },
  catppuccin: {
    dark: { backgroundColor: "#11111b", titleBarColor: "#11111b", borderColor: "#45475a", symbolColor: "#cdd6f4" },
    light: { backgroundColor: "#eff1f5", titleBarColor: "#dce0e8", borderColor: "#bcc0cc", symbolColor: "#4c4f69" },
  },
  dracula: {
    dark: { backgroundColor: "#1e1f29", titleBarColor: "#191a21", borderColor: "#44475a", symbolColor: "#f8f8f2" },
    light: { backgroundColor: "#f8f8f2", titleBarColor: "#ecebe3", borderColor: "#c8c6ba", symbolColor: "#282a36" },
  },
  "high-contrast": {
    dark: { backgroundColor: "#000000", titleBarColor: "#000000", borderColor: "#7a828e", symbolColor: "#ffffff" },
    light: { backgroundColor: "#ffffff", titleBarColor: "#f3f4f6", borderColor: "#374151", symbolColor: "#000000" },
  },
};

export function normalizeAppearanceSettings(value: unknown): AppearanceSettings {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return { ...DEFAULT_APPEARANCE_SETTINGS };
  }
  const raw = value as Record<string, unknown>;
  const mode = typeof raw.mode === "string" && VALID_MODES.has(raw.mode)
    ? (raw.mode as AppearanceMode)
    : DEFAULT_APPEARANCE_SETTINGS.mode;
  const palette = typeof raw.palette === "string" && VALID_PALETTES.has(raw.palette)
    ? (raw.palette as AppearancePaletteId)
    : DEFAULT_APPEARANCE_SETTINGS.palette;
  const terminalFollowsLightMode = typeof raw.terminalFollowsLightMode === "boolean"
    ? raw.terminalFollowsLightMode
    : DEFAULT_APPEARANCE_SETTINGS.terminalFollowsLightMode;
  return { mode, palette, terminalFollowsLightMode };
}

export function resolveThemeMode(mode: AppearanceMode, osShouldUseDarkColors: boolean): ResolvedTheme {
  if (mode === "light") return "light";
  if (mode === "dark") return "dark";
  return osShouldUseDarkColors ? "dark" : "light";
}

export function resolveAppearance(
  settings: AppearanceSettings,
  osShouldUseDarkColors: boolean,
): ResolvedAppearance {
  return {
    ...settings,
    resolvedTheme: resolveThemeMode(settings.mode, osShouldUseDarkColors),
  };
}

export function getWindowChromeColors(
  resolvedTheme: ResolvedTheme,
  palette: AppearancePaletteId,
): WindowChromeColors {
  return CHROME_COLORS[palette]?.[resolvedTheme] ?? CHROME_COLORS.phosphor.dark;
}
