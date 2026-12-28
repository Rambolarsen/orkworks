import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  APPEARANCE_PALETTES,
  DEFAULT_APPEARANCE_SETTINGS,
  getWindowChromeColors,
  normalizeAppearanceSettings,
  resolveAppearance,
  resolveThemeMode,
} from "../electron/appearance.ts";
import { readSettings, writeSettings } from "../electron/settingsMemory.ts";
import { applyWindowChrome, getWindowChromeOptions } from "../electron/windowChrome.ts";
import {
  APPEARANCE_PALETTE_OPTIONS,
  applyAppearance,
  getCurrentResolvedAppearance,
  getCurrentTerminalTheme,
  subscribeAppearance,
} from "../src/theme.ts";
import { getTerminalAppearanceOptions, getTerminalTheme, orkworksTerminalTheme, resolveTerminalThemeMode } from "../src/terminalTheme.ts";

function parseTokensCss(): Record<string, Record<string, string>> {
  const css = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");
  const blocks: Record<string, Record<string, string>> = {};
  const blockRe = /(:root(?:\[[^\]]+\])*)\s*\{([^}]*)\}/g;
  for (const match of css.matchAll(blockRe)) {
    const selector = match[1];
    const body = match[2];
    const vars: Record<string, string> = {};
    for (const varMatch of body.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
      vars[varMatch[1]] = varMatch[2].trim();
    }
    blocks[selector] = vars;
  }
  return blocks;
}

function resolveCssVar(env: Record<string, string>, token: string): string {
  const seen = new Set<string>();
  let value = env[token] ?? "";
  while (value.startsWith("var(") && !seen.has(value)) {
    seen.add(value);
    const inner = value.slice(4, -1).trim();
    value = env[inner] ?? "";
  }
  return value;
}

function relativeLuminance(hex: string): number {
  const clean = hex.replace(/^#/, "");
  const full = clean.length === 3 ? clean.split("").map((c) => c + c).join("") : clean;
  const channels = [0, 2, 4].map((offset) => {
    const s = parseInt(full.slice(offset, offset + 2), 16) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

function contrastRatio(hexA: string, hexB: string): number {
  const a = relativeLuminance(hexA);
  const b = relativeLuminance(hexB);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

test("normalizeAppearanceSettings applies backward-compatible defaults and rejects invalid inputs", () => {
  assert.deepEqual(normalizeAppearanceSettings(undefined), DEFAULT_APPEARANCE_SETTINGS);
  assert.deepEqual(normalizeAppearanceSettings(null), DEFAULT_APPEARANCE_SETTINGS);
  assert.deepEqual(normalizeAppearanceSettings([]), DEFAULT_APPEARANCE_SETTINGS);
  assert.deepEqual(
    normalizeAppearanceSettings({ mode: "bogus", palette: "unknown", terminalFollowsLightMode: "yes" }),
    DEFAULT_APPEARANCE_SETTINGS,
  );
  assert.deepEqual(
    normalizeAppearanceSettings({ mode: "system", palette: "dracula", terminalFollowsLightMode: true }),
    { mode: "system", palette: "dracula", terminalFollowsLightMode: true },
  );
});

test("resolveThemeMode follows OS only in system mode and preserves explicit light/dark overrides", () => {
  assert.equal(resolveThemeMode("system", true), "dark");
  assert.equal(resolveThemeMode("system", false), "light");
  assert.equal(resolveThemeMode("dark", false), "dark");
  assert.equal(resolveThemeMode("dark", true), "dark");
  assert.equal(resolveThemeMode("light", true), "light");
  assert.equal(resolveThemeMode("light", false), "light");

  const resolved = resolveAppearance(
    { mode: "system", palette: "gruvbox", terminalFollowsLightMode: true },
    false,
  );
  assert.deepEqual(resolved, {
    mode: "system",
    palette: "gruvbox",
    terminalFollowsLightMode: true,
    resolvedTheme: "light",
  });
});

test("settingsMemory preserves backward compatibility for legacy files and round-trips appearance", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-appearance-settings-"));
  try {
    writeFileSync(join(dir, "settings.json"), JSON.stringify({ version: 1 }));
    const loadedLegacy = readSettings(dir);
    assert.deepEqual(loadedLegacy.appearance, DEFAULT_APPEARANCE_SETTINGS);

    const updated = {
      ...loadedLegacy,
      appearance: { mode: "system" as const, palette: "tokyo-night" as const, terminalFollowsLightMode: true },
    };
    writeSettings(dir, updated);
    const reloaded = readSettings(dir);
    assert.deepEqual(reloaded.appearance, updated.appearance);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Electron window chrome colors match tokens.css across every palette and mode", () => {
  const blocks = parseTokensCss();
  for (const palette of APPEARANCE_PALETTES) {
    for (const mode of ["dark", "light"] as const) {
      const env: Record<string, string> = { ...blocks[":root"] };
      if (mode === "light") Object.assign(env, blocks[':root[data-theme="light"]']);
      if (palette !== "phosphor") {
        Object.assign(env, blocks[`:root[data-palette="${palette}"]`]);
        if (mode === "light") Object.assign(env, blocks[`:root[data-theme="light"][data-palette="${palette}"]`]);
      }
      const chrome = getWindowChromeColors(mode, palette);
      assert.equal(chrome.backgroundColor, resolveCssVar(env, "--surface-0"), `${palette} ${mode} background`);
      assert.equal(chrome.titleBarColor, resolveCssVar(env, "--surface-titlebar"), `${palette} ${mode} titlebar`);
      assert.equal(chrome.borderColor, resolveCssVar(env, "--border-default"), `${palette} ${mode} border`);
      assert.equal(chrome.symbolColor, resolveCssVar(env, "--text-primary"), `${palette} ${mode} symbol`);
    }
  }

  const lightPrimer = getWindowChromeColors("light", "primer");
  const winOptions = getWindowChromeOptions("win32", lightPrimer);
  assert.equal(winOptions.backgroundColor, "#ffffff");
  assert.deepEqual(winOptions.titleBarOverlay, { color: "#f6f8fa", symbolColor: "#1f2328", height: 37 });

  const calls: { bg?: string; overlay?: { color: string; symbolColor: string; height: number } } = {};
  applyWindowChrome(
    {
      setBackgroundColor: (bg) => { calls.bg = bg; },
      setIcon() {},
      setTitleBarOverlay: (overlay) => { calls.overlay = overlay; },
    },
    "win32",
    lightPrimer,
    "/assets/icon.ico",
  );
  assert.equal(calls.bg, "#ffffff");
  assert.deepEqual(calls.overlay, { color: "#f6f8fa", symbolColor: "#1f2328", height: 37 });
});

test("only Windows uses the theme border on startup and live appearance changes", () => {
  const dark = getWindowChromeColors("dark", "phosphor");
  const light = getWindowChromeColors("light", "primer");
  for (const platform of ["win32", "darwin", "linux"] as const) {
    const options = getWindowChromeOptions(platform, dark);
    assert.equal(options.accentColor, platform === "win32" ? "#2e333d" : undefined);

    const accents: string[] = [];
    applyWindowChrome(
      { setBackgroundColor() {}, setIcon() {}, setAccentColor: (color) => accents.push(color) },
      platform,
      light,
      "/assets/icon.ico",
    );
    assert.deepEqual(accents, platform === "win32" ? ["#d0d7de"] : []);
  }
});

test("live window appearance updates the Linux window icon", () => {
  const icons: string[] = [];
  applyWindowChrome(
    { setBackgroundColor() {}, setIcon: (icon: string) => icons.push(icon) },
    "linux",
    getWindowChromeColors("light", "primer"),
    "/assets/icon.png",
  );
  applyWindowChrome(
    { setBackgroundColor() {}, setIcon: (icon: string) => icons.push(icon) },
    "linux",
    getWindowChromeColors("dark", "primer"),
    "/assets/icon-dark.png",
  );
  assert.deepEqual(icons, ["/assets/icon.png", "/assets/icon-dark.png"]);
});

test("all 8 palettes in Dark and Light modes pass WCAG contrast and keep attention states distinct", () => {
  const blocks = parseTokensCss();
  const appCss = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const descriptionTextToken = /\.appearance-palette-description\s*\{[^}]*\bcolor:\s*var\((--[a-z-]+)\)/.exec(appCss)?.[1];
  assert.ok(descriptionTextToken, "palette descriptions use a semantic color token");
  assert.equal(APPEARANCE_PALETTE_OPTIONS.length, 8);
  assert.deepEqual(
    APPEARANCE_PALETTE_OPTIONS.map((p) => p.id),
    [...APPEARANCE_PALETTES],
  );

  for (const palette of APPEARANCE_PALETTES) {
    for (const mode of ["dark", "light"] as const) {
      const env: Record<string, string> = { ...blocks[":root"] };
      if (mode === "light") Object.assign(env, blocks[':root[data-theme="light"]']);
      if (palette !== "phosphor") {
        Object.assign(env, blocks[`:root[data-palette="${palette}"]`]);
        if (mode === "light") Object.assign(env, blocks[`:root[data-theme="light"][data-palette="${palette}"]`]);
      }

      const checks: Array<[string, string, number]> = [
        ["--text-primary", "--surface-0", palette === "high-contrast" ? 7.0 : 4.5],
        ["--text-primary", "--surface-1", palette === "high-contrast" ? 7.0 : 4.5],
        ["--text-primary", "--surface-2", palette === "high-contrast" ? 7.0 : 4.5],
        ["--text-secondary", "--surface-1", 4.5],
        ["--text-muted", "--surface-1", palette === "high-contrast" ? 4.5 : 3.5],
        ["--text-muted", "--surface-active", palette === "high-contrast" ? 4.5 : 3.5],
        ["--text-on-accent", "--accent-bg", 4.5],
        ["--text-on-accent", "--accent-bg-hover", 4.5],
        [descriptionTextToken, "--surface-active", 4.5],
        ["--text-secondary", "--surface-3", 3.0],
        ["--accent", "--surface-1", 4.5],
        ["--accent-strong", "--surface-1", 4.5],
        ["--state-ok", "--surface-1", 4.5],
        ["--state-warn", "--surface-1", 4.5],
        ["--state-error", "--surface-1", 4.5],
        ["--state-info", "--surface-1", 4.5],
      ];
      for (const [fg, bg, minRatio] of checks) {
        const fgColor = resolveCssVar(env, fg);
        const bgColor = resolveCssVar(env, bg);
        const actual = contrastRatio(fgColor, bgColor);
        assert.ok(
          actual >= minRatio,
          `${palette} (${mode}) ${fg} (${fgColor}) on ${bg} (${bgColor}) contrast ${actual.toFixed(2)} < ${minRatio}`,
        );
      }

      const attentionColors = new Set([
        resolveCssVar(env, "--attention-needs-you"),
        resolveCssVar(env, "--attention-blocked"),
        resolveCssVar(env, "--attention-failed"),
        resolveCssVar(env, "--attention-done"),
      ]);
      assert.equal(
        attentionColors.size,
        4,
        `${palette} (${mode}) must keep needs-you, blocked, failed, and done visually distinct`,
      );
    }
  }
});

test("session titles and timestamps remain readable across palettes and row states", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const rowRules = css.match(/\.session-row--remembered\s*\{[^}]*\}/g) ?? [];
  assert.ok(rowRules.every(rule => !/\bopacity\s*:/.test(rule)), "historical row must not dim its status and controls");
  const historicalTitle = /\.session-row--remembered \.session-row-label\s*\{[^}]*\bcolor:\s*var\((--[a-z-]+)\)/.exec(css)?.[1];
  const timestamp = /\.session-row-time\s*\{[^}]*\bcolor:\s*var\((--[a-z-]+)\)/.exec(css)?.[1];
  const hover = /\.session-row:hover\s*\{[^}]*\bbackground:\s*var\((--[a-z0-9-]+)\)/.exec(css)?.[1];
  const hoverOutline = /\.session-row:hover\s*\{[^}]*\bbox-shadow:\s*inset 0 0 0 1px var\((--[a-z0-9-]+)\)/.exec(css)?.[1];
  assert.ok(historicalTitle && timestamp && hover, "session styles use semantic colors");
  assert.match(css, /\.session-row-label\s*\{[^}]*font-size:\s*var\(--text-sm\)/, "preserve compact session titles");
  const blocks = parseTokensCss();
  for (const palette of APPEARANCE_PALETTES) {
    for (const mode of ["dark", "light"] as const) {
      const env = { ...blocks[":root"] };
      if (mode === "light") Object.assign(env, blocks[':root[data-theme="light"]']);
      if (palette !== "phosphor") {
        Object.assign(env, blocks[`:root[data-palette="${palette}"]`]);
        if (mode === "light") Object.assign(env, blocks[`:root[data-theme="light"][data-palette="${palette}"]`]);
      }
      if (resolveCssVar(env, hover) === resolveCssVar(env, "--surface-0")) {
        assert.ok(hoverOutline, `${palette} ${mode}: identical hover fill needs an outline`);
        assert.ok(contrastRatio(resolveCssVar(env, hoverOutline), resolveCssVar(env, hover)) >= 3,
          `${palette} ${mode}: hover outline must contrast with the fill`);
      }
      for (const bg of ["--surface-0", hover, "--surface-2"]) {
        assert.ok(contrastRatio(resolveCssVar(env, "--text-muted"), resolveCssVar(env, bg)) >= 4.5,
          `${palette} ${mode}: muted session activity must be readable on ${bg}`);
      }
      for (const fg of ["--text-primary", historicalTitle, timestamp]) {
        for (const bg of ["--surface-0", hover, "--surface-2", "--surface-3"]) {
          const contrast = contrastRatio(resolveCssVar(env, fg), resolveCssVar(env, bg));
          assert.ok(contrast >= 4.5, `${palette} ${mode}: ${fg} on ${bg} scores ${contrast.toFixed(2)}`);
        }
      }
    }
  }
});

test("terminal themes stay dark by default in Light mode and switch to light only when opted in", () => {
  assert.equal(resolveTerminalThemeMode("light", false), "dark");
  assert.equal(resolveTerminalThemeMode("light", true), "light");
  assert.equal(resolveTerminalThemeMode("dark", true), "dark");

  assert.equal(getTerminalTheme("phosphor", "dark", false), orkworksTerminalTheme);
  assert.equal(getTerminalTheme("phosphor", "light", false), orkworksTerminalTheme);

  const draculaDark = getTerminalTheme("dracula", "light", false);
  const draculaLight = getTerminalTheme("dracula", "light", true);
  assert.equal(draculaDark.background, "#282a36");
  assert.equal(draculaLight.background, "#f8f8f2");
  assert.ok(contrastRatio(draculaDark.foreground!, draculaDark.background!) >= 7.0);
  assert.ok(contrastRatio(draculaLight.foreground!, draculaLight.background!) >= 7.0);

  for (const palette of APPEARANCE_PALETTES) {
    for (const mode of ["dark", "light"] as const) {
      const { theme, minimumContrastRatio } = getTerminalAppearanceOptions(palette, mode, mode === "light");
      assert.equal(minimumContrastRatio, mode === "light" ? 4.5 : 1);
      assert.equal(getTerminalAppearanceOptions(palette, "light", false).minimumContrastRatio, 1);
      assert.ok(theme.background && theme.foreground && theme.cursor && theme.blue, `${palette} ${mode} terminal colors`);
      assert.ok(
        contrastRatio(theme.foreground, theme.background) >= 6.0,
        `${palette} ${mode} terminal fg/bg contrast must stay readable`,
      );
      assert.ok(
        contrastRatio(theme.blue, theme.background) >= 4.0,
        `${palette} ${mode} terminal blue (${theme.blue}) on bg (${theme.background}) contrast must stay readable`,
      );
    }
  }
});

test("applyAppearance updates document attributes, terminal CSS vars, and live subscribers", () => {
  const props = new Map<string, string>();
  const fakeRoot = {
    dataset: {} as Record<string, string>,
    style: {
      setProperty: (key: string, value: string) => { props.set(key, value); },
    },
  } as unknown as HTMLElement;

  const received: Array<{ palette: string; resolvedTheme: string; termBg: string | undefined }> = [];
  const unsubscribe = subscribeAppearance((appearance, terminalTheme) => {
    received.push({
      palette: appearance.palette,
      resolvedTheme: appearance.resolvedTheme,
      termBg: terminalTheme.background,
    });
  });

  try {
    applyAppearance(
      { mode: "light", palette: "gruvbox", terminalFollowsLightMode: false, resolvedTheme: "light" },
      fakeRoot,
    );
    assert.equal(fakeRoot.dataset.theme, "light");
    assert.equal(fakeRoot.dataset.palette, "gruvbox");
    assert.equal(fakeRoot.dataset.terminalTheme, "dark");
    assert.equal(props.get("--term-bg"), "#1d2021");

    applyAppearance(
      { mode: "light", palette: "gruvbox", terminalFollowsLightMode: true, resolvedTheme: "light" },
      fakeRoot,
    );
    assert.equal(fakeRoot.dataset.terminalTheme, "light");
    assert.equal(props.get("--term-bg"), "#fbf1c7");
    assert.equal(props.get("--term-blue"), "#076678");
    assert.equal(getCurrentResolvedAppearance().palette, "gruvbox");
    assert.equal(getCurrentTerminalTheme().background, "#fbf1c7");
    assert.equal(received.length, 2);
    assert.equal(received[1].termBg, "#fbf1c7");
  } finally {
    unsubscribe();
    applyAppearance({ ...DEFAULT_APPEARANCE_SETTINGS, resolvedTheme: "dark" }, fakeRoot);
  }
});

test("Phosphor Dark matches the opaque xterm background to the terminal panel", () => {
  const properties = new Map<string, string>();
  const root = {
    dataset: {},
    style: { setProperty: (key: string, value: string) => properties.set(key, value) },
  } as unknown as HTMLElement;
  const current = getCurrentResolvedAppearance();
  try {
    const theme = applyAppearance({ ...DEFAULT_APPEARANCE_SETTINGS, resolvedTheme: "dark" }, root);
    assert.equal(theme.background, "#111319");
    assert.equal(properties.get("--term-bg"), "#111319");
  } finally {
    applyAppearance(current, root);
  }
});

test("App.css uses semantic tokens rather than broken fallback literals for borders, errors, and backdrops", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  assert.doesNotMatch(css, /var\(--border,/);
  assert.doesNotMatch(css, /var\(--error,/);
  assert.doesNotMatch(css, /#0005|#0008/);
});

test("session group heading text meets 4.5:1 on its sticky surface in all palettes and modes", () => {
  const blocks = parseTokensCss();
  const appCss = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const rule = /\.session-group-header\s*\{([^}]*)\}/.exec(appCss)?.[1] ?? "";
  const token = /(?:^|[;\s])color:\s*var\((--[a-z-]+)\)/.exec(rule)?.[1];
  const surface = /background:\s*var\((--[a-z0-9-]+)\)/.exec(rule)?.[1];
  assert.ok(token && surface, "group header uses semantic color and background tokens");
  for (const palette of APPEARANCE_PALETTES) {
    for (const mode of ["dark", "light"] as const) {
      const env: Record<string, string> = { ...blocks[":root"] };
      if (mode === "light") Object.assign(env, blocks[':root[data-theme="light"]']);
      if (palette !== "phosphor") {
        Object.assign(env, blocks[`:root[data-palette="${palette}"]`]);
        if (mode === "light") Object.assign(env, blocks[`:root[data-theme="light"][data-palette="${palette}"]`]);
      }
      const actual = contrastRatio(resolveCssVar(env, token), resolveCssVar(env, surface));
      assert.ok(actual >= 4.5, `${palette} (${mode}) ${token} on ${surface} contrast ${actual.toFixed(2)} < 4.5`);
    }
  }
});
