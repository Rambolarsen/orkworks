import type { ITheme } from "@xterm/xterm";
import type {
  AppearanceMode,
  AppearancePaletteId,
  AppearanceSettings,
  ResolvedAppearance,
  ResolvedTheme,
} from "./appSettingsTypes.ts";
import { getTerminalAppearanceOptions, getTerminalTheme, resolveTerminalThemeMode } from "./terminalTheme.ts";

export interface PaletteOption {
  id: AppearancePaletteId;
  label: string;
  description: string;
  swatches: Record<ResolvedTheme, { surface: string; panel: string; accent: string; ok: string; warn: string }>;
}

export const APPEARANCE_MODES: readonly { id: AppearanceMode; label: string }[] = [
  { id: "system", label: "System" },
  { id: "light", label: "Light" },
  { id: "dark", label: "Dark" },
];

export const APPEARANCE_PALETTE_OPTIONS: readonly PaletteOption[] = [
  {
    id: "phosphor",
    label: "Phosphor",
    description: "OrkWorks graphite and lime",
    swatches: {
      dark: { surface: "#0c0d10", panel: "#181b22", accent: "#9dc520", ok: "#56d364", warn: "#e3b341" },
      light: { surface: "#ffffff", panel: "#eef0f3", accent: "#557900", ok: "#1a7f37", warn: "#9a6700" },
    },
  },
  {
    id: "primer",
    label: "Primer",
    description: "Crisp neutral slate and cobalt blue",
    swatches: {
      dark: { surface: "#0d1117", panel: "#21262d", accent: "#58a6ff", ok: "#3fb950", warn: "#d29922" },
      light: { surface: "#ffffff", panel: "#f6f8fa", accent: "#0969da", ok: "#1a7f37", warn: "#9a6700" },
    },
  },
  {
    id: "tokyo-night",
    label: "Tokyo Night",
    description: "Cool indigo surfaces and periwinkle",
    swatches: {
      dark: { surface: "#16161e", panel: "#24283b", accent: "#7aa2f7", ok: "#9ece6a", warn: "#e0af68" },
      light: { surface: "#e1e2e7", panel: "#d5d6db", accent: "#2e59b8", ok: "#33635c", warn: "#7c5c2e" },
    },
  },
  {
    id: "nord",
    label: "Nord",
    description: "Arctic polar night and frost cyan",
    swatches: {
      dark: { surface: "#242933", panel: "#3b4252", accent: "#88c0d0", ok: "#a3be8c", warn: "#ebcb8b" },
      light: { surface: "#eceff4", panel: "#e5e9f0", accent: "#3b6ea5", ok: "#4d7c3f", warn: "#8a6219" },
    },
  },
  {
    id: "gruvbox",
    label: "Gruvbox",
    description: "Warm charcoal, parchment, and amber",
    swatches: {
      dark: { surface: "#1d2021", panel: "#32302f", accent: "#fabd2f", ok: "#b8bb26", warn: "#fe8019" },
      light: { surface: "#fbf1c7", panel: "#f2e5bc", accent: "#9d5c06", ok: "#5e630c", warn: "#af3a03" },
    },
  },
  {
    id: "catppuccin",
    label: "Catppuccin",
    description: "Mocha dark and Latte light with mauve",
    swatches: {
      dark: { surface: "#11111b", panel: "#262637", accent: "#cba6f7", ok: "#a6e3a1", warn: "#f9e2af" },
      light: { surface: "#eff1f5", panel: "#e6e9ef", accent: "#7c2ae8", ok: "#2b7519", warn: "#965806" },
    },
  },
  {
    id: "dracula",
    label: "Dracula",
    description: "Deep violet charcoal and bright purple",
    swatches: {
      dark: { surface: "#1e1f29", panel: "#313442", accent: "#bd93f9", ok: "#50fa7b", warn: "#f1fa8c" },
      light: { surface: "#f8f8f2", panel: "#efeee6", accent: "#6438b8", ok: "#1f7a3d", warn: "#8c6100" },
    },
  },
  {
    id: "high-contrast",
    label: "High Contrast",
    description: "Maximum text and border contrast",
    swatches: {
      dark: { surface: "#000000", panel: "#141418", accent: "#6cb6ff", ok: "#56d364", warn: "#ffd33d" },
      light: { surface: "#ffffff", panel: "#f3f4f6", accent: "#0550ae", ok: "#0d5c26", warn: "#734800" },
    },
  },
];

export const DEFAULT_APPEARANCE_SETTINGS: AppearanceSettings = {
  mode: "dark",
  palette: "phosphor",
  terminalFollowsLightMode: false,
};

const VALID_MODES = new Set<string>(APPEARANCE_MODES.map((m) => m.id));
const VALID_PALETTES = new Set<string>(APPEARANCE_PALETTE_OPTIONS.map((p) => p.id));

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

export function resolveThemeMode(mode: AppearanceMode, osPrefersDark: boolean): ResolvedTheme {
  if (mode === "light") return "light";
  if (mode === "dark") return "dark";
  return osPrefersDark ? "dark" : "light";
}

export function resolveAppearance(
  settings: AppearanceSettings,
  osPrefersDark: boolean,
): ResolvedAppearance {
  return {
    ...settings,
    resolvedTheme: resolveThemeMode(settings.mode, osPrefersDark),
  };
}

let currentAppearance: ResolvedAppearance = {
  ...DEFAULT_APPEARANCE_SETTINGS,
  resolvedTheme: "dark",
};

type AppearanceListener = (appearance: ResolvedAppearance, terminalTheme: ITheme) => void;
const listeners = new Set<AppearanceListener>();
let pendingAppearancePreview: symbol | null = null;

export function applyMainProcessAppearance(appearance: ResolvedAppearance): void {
  if (!pendingAppearancePreview) applyAppearance(appearance);
}

export function previewAppearance(appearance: ResolvedAppearance) {
  const preview = Symbol();
  pendingAppearancePreview = preview;
  applyAppearance(appearance);

  return (resolved: ResolvedAppearance) => {
    if (pendingAppearancePreview !== preview) return;
    pendingAppearancePreview = null;
    applyAppearance(resolved);
  };
}

export function getCurrentResolvedAppearance(): ResolvedAppearance {
  return currentAppearance;
}

export function getCurrentTerminalTheme(): ITheme {
  return getCurrentTerminalAppearanceOptions().theme;
}

export function getCurrentTerminalAppearanceOptions() {
  return getTerminalAppearanceOptions(
    currentAppearance.palette,
    currentAppearance.resolvedTheme,
    currentAppearance.terminalFollowsLightMode,
  );
}

export function subscribeAppearance(listener: AppearanceListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function applyAppearance(
  appearance: ResolvedAppearance,
  root: HTMLElement | null = typeof document !== "undefined" ? document.documentElement : null,
): ITheme {
  const normalized = normalizeAppearanceSettings(appearance);
  const resolvedTheme: ResolvedTheme = appearance.resolvedTheme === "light" ? "light" : "dark";
  currentAppearance = { ...normalized, resolvedTheme };
  const terminalTheme = getTerminalTheme(
    currentAppearance.palette,
    currentAppearance.resolvedTheme,
    currentAppearance.terminalFollowsLightMode,
  );
  if (root) {
    root.dataset.theme = currentAppearance.resolvedTheme;
    root.dataset.palette = currentAppearance.palette;
    root.dataset.terminalTheme = resolveTerminalThemeMode(
      currentAppearance.resolvedTheme,
      currentAppearance.terminalFollowsLightMode,
    );
    if (terminalTheme.background) {
      // xterm can reveal the watermark through transparent cells. Its panel stays opaque.
      root.style.setProperty("--term-bg", terminalTheme.background.replace(/^(#[0-9a-f]{6})[0-9a-f]{2}$/i, "$1"));
    }
    if (terminalTheme.foreground) {
      root.style.setProperty("--term-fg", terminalTheme.foreground);
    }
    if (terminalTheme.cursor) {
      root.style.setProperty("--term-cursor", terminalTheme.cursor);
    }
    if (terminalTheme.blue) {
      root.style.setProperty("--term-blue", terminalTheme.blue);
    }
  }
  for (const listener of listeners) {
    listener(currentAppearance, terminalTheme);
  }
  return terminalTheme;
}
