import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

if (process.versions.electron) {
  const progress = stage => console.error("[shell-fixture]", stage);
  progress("importing Electron");
  const { app, BrowserWindow } = await import("electron");
  app.on("will-quit", () => progress("app will-quit"));
  app.on("quit", (_event, code) => progress(`app quit: ${code}`));
  process.on("exit", code => progress(`process exit: ${code}`));
  app.disableHardwareAcceleration();
  app.setPath("userData", process.env.ORKWORKS_CONTROLS_PALETTE_DIR + "/profile");
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const win = new BrowserWindow({
      show: false, width: 800, height: 600,
      webPreferences: { partition: "orkworks-controls-palette" },
    });
    let exitCode = 0;
    try {
      assert.equal(win.webContents.session.isPersistent(), false, "palette fixture must use an in-memory renderer session");
      progress("loading fixture");
      await win.loadFile(process.env.ORKWORKS_CONTROLS_PALETTE_DIR + "/index.html");
      const evaluate = source => win.webContents.executeJavaScript(source);
      progress("waiting for renderer");
      const deadline = Date.now() + 6000;
      while (!(await evaluate("!!window.fixture && !!document.querySelector('.ui-segmented-option--active')"))) {
        assert.ok(Date.now() < deadline, "Shared controls did not mount");
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      const palettes = await evaluate("fixture.palettes");
      assert.equal(palettes.length, 8);
      assert.equal(new Set(palettes).size, palettes.length);

      // Hidden windows may omit focus-visible. Force just the paint state on
      // real rendered controls; keyboard traversal is covered by shell fixtures.
      progress("evaluate: force control states");
      win.webContents.debugger.attach("1.3");
      await win.webContents.debugger.sendCommand("DOM.enable");
      await win.webContents.debugger.sendCommand("CSS.enable");
      const { root } = await win.webContents.debugger.sendCommand("DOM.getDocument");
      const outlineSelectors = [
        ".ui-button--primary", ".ui-button--secondary", ".ui-button--ghost",
        ".ui-toggle--healthy", ".ui-segmented-option--active",
      ];
      for (const [selector, pseudoClass] of [
        ...outlineSelectors.map(selector => [selector, "focus-visible"]),
        [".ui-input", "focus"],
        ["#hover-input", "hover"],
        ["#disabled-input", "hover"],
        [".settings-modal .ui-button--secondary", "hover"],
        [".ui-button--secondary:disabled", "hover"],
        [".settings-config-item-header", "hover"],
        [".shell-region-header button[data-test='shell-btn-hover']", "hover"],
        [".shell-region-header button[data-test='shell-btn-disabled']", "hover"],
        [".shell-region-header button[data-test='shell-btn-aria-disabled']", "hover"],
        [".recommendations-tab--active", "hover"],
        [".recommendation-dismiss:disabled", "hover"],
        [".recommendation-expand:disabled", "hover"],
        [".git-changes button[data-test='git-btn-disabled']", "hover"],
        [".git-changes-mode button[aria-pressed='true']", "hover"],
        [".review-actions .review-step-switcher button[aria-pressed='true']", "hover"],
        [".review-actions button[data-test='review-btn-disabled']", "hover"],
      ]) {
        const { nodeId } = await win.webContents.debugger.sendCommand("DOM.querySelector", {
          nodeId: root.nodeId, selector,
        });
        assert.ok(nodeId, selector);
        await win.webContents.debugger.sendCommand("CSS.forcePseudoState", {
          nodeId, forcedPseudoClasses: [pseudoClass],
        });
      }

      progress("evaluate: palette and mode checks");
      for (const palette of palettes) {
        for (const mode of ["dark", "light"]) {
          await evaluate(`fixture.apply(${JSON.stringify(palette)}, ${JSON.stringify(mode)})`);
          const actual = await evaluate(`fixture.sample(${JSON.stringify(outlineSelectors)})`);
          const { colors, outlines, controls, contrasts, states, appearance, toastRackTop } = actual;
          const context = palette + " " + mode;
          assert.deepEqual(appearance, [palette, mode], context + " applied appearance");
          for (const [selector, outline] of Object.entries(outlines)) {
            assert.deepEqual(outline, [colors.focus, "solid", "2px", "2px"], context + " " + selector);
          }
          assert.deepEqual(controls, {
            primary: [colors.accentBg, colors.onAccent, colors.accentStrong],
            secondary: [colors.surface3, colors.secondaryLabel, colors.secondaryLabel],
            settingsSecondary: [colors.secondaryHover, colors.secondaryLabel, colors.secondaryLabel],
            disabledSecondary: [colors.surface3, colors.secondaryLabel, colors.secondaryLabel],
            ghost: ["rgba(0, 0, 0, 0)", colors.textSecondary, "rgba(0, 0, 0, 0)"],
            input: [colors.surface0, colors.textPrimary, colors.focus],
            inputBorder: ["solid", "1px"],
            hoverInput: [colors.surface0, colors.textPrimary, colors.textMuted],
            disabledInput: [colors.surface0, colors.textPrimary, colors.border],
            disabledInputState: ["0.6", "not-allowed"],
            settingsCards: [colors.surface2, colors.surface2, colors.surface2, colors.surface2],
            settingsConfigHeaderHover: colors.surface2,
            shellHeaderHover: [colors.surface3, colors.textPrimary, "rgba(0, 0, 0, 0)"],
            shellHeaderDisabledHover: ["rgba(0, 0, 0, 0)", colors.textSecondary, "rgba(0, 0, 0, 0)"],
            shellHeaderDisabledState: ["0.55", "not-allowed"],
            shellHeaderAriaDisabledHover: ["rgba(0, 0, 0, 0)", colors.textSecondary, "rgba(0, 0, 0, 0)"],
            shellHeaderAriaDisabledState: ["0.55", "not-allowed"],
            recommendationFix: [colors.surface2, colors.secondaryLabel, colors.secondaryLabel],
            recommendationDismissDisabled: [colors.surface2, colors.textPrimary, colors.border],
            recommendationDismissDisabledState: ["0.65", "wait"],
            recommendationExpandDisabled: [colors.surface2, colors.textPrimary, colors.border],
            recommendationExpandDisabledState: ["0.5", "not-allowed"],
            recommendationsActiveTabHover: [colors.surfaceActive, colors.textPrimary, colors.accent],
            titlebarSettings: [colors.surface2, colors.textPrimary, colors.border],
            gitDisabledHover: [colors.surface2, colors.textSecondary, colors.border],
            gitDisabledState: ["0.55", "not-allowed"],
            gitModeActiveHover: [colors.surfaceActive, colors.textPrimary, colors.textPrimary],
            reviewStepActiveHover: [colors.surfaceActive, colors.textPrimary, colors.textPrimary],
            reviewDisabledHover: ["rgba(0, 0, 0, 0)", colors.textSecondary, "rgba(0, 0, 0, 0)"],
            reviewDisabledState: ["0.55", "not-allowed"],
            recommendationImpact: [
              [colors.errorBg, colors.error],
              [colors.warnBg, colors.warn],
              [colors.okBg, colors.ok],
            ],
            recommendationOriginMarginLeft: "0px",
            healthy: colors.ok,
            off: colors.surface3,
            warning: colors.attention,
            error: colors.error,
            selected: [colors.surfaceActive, colors.textPrimary, colors.border],
          }, context);
          assert.equal(colors.secondaryLabel, colors.secondaryAccentExpected, context + " secondary button follows palette accent");
          assert.ok(contrasts.secondaryLabel >= 4.5, context + " secondary label contrast");
          assert.ok(contrasts.secondaryHoverLabel >= 4.5, context + " hovered secondary label contrast");
          assert.ok(contrasts.secondaryBoundary >= 3, context + " secondary border on raised surfaces");
          assert.ok(contrasts.settingsCardText >= 4.5, context + " Settings card primary text contrast");
          assert.ok(contrasts.settingsCardSecondary >= 4.5, context + " Settings card secondary text contrast");
          assert.ok(contrasts.shellHeaderHover >= 4.5, context + " hovered shell header button contrast");
          assert.ok(contrasts.recommendationFix >= 4.5, context + " Fix with AI button contrast");
          assert.ok(contrasts.titlebarSettings >= 4.5, context + " titlebar Settings button contrast");
          assert.ok(toastRackTop >= 50, context + " toast rack clears the 38px titlebar");
          assert.deepEqual(states, {
            inputLabel: "Retention days",
            ghostName: "Dismiss",
            disabled: true,
            switchChecked: "true",
            switchName: "Provider",
            switchDescription: "Connected",
            offChecked: "false",
            selected: "true",
            selectedTabIndex: 0,
            unselected: "false",
            unselectedTabIndex: -1,
            radioGroupName: "Appearance",
          }, context + " accessible state");
        }
      }
      progress("palette assertions passed");
      console.log("Rendered shared controls verified across all 16 palette/mode combinations.");
    } catch (error) {
      exitCode = 1;
      console.error(error);
    } finally {
      progress("detaching debugger");
      if (win.webContents.debugger.isAttached()) win.webContents.debugger.detach();
      progress("destroying window");
      win.destroy();
      progress(`exiting app: ${exitCode}`);
      app.exit(exitCode);
    }
  }).catch(error => {
    console.error(error);
    progress("exiting app: 1");
    app.exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  const { createRequire } = await import("node:module");
  const { mkdtempSync, readFileSync, writeFileSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const { build } = await import("esbuild");
  const { runShellSubprocess, assertShellSubprocess, classifyShellSubprocessTimeout } = await import("./fixtures/shellSubprocess.mjs");
  const require = createRequire(import.meta.url);

  test("shared controls render semantic colors and accessible states in every palette and mode", async () => {
    const directory = mkdtempSync(join(tmpdir(), "orkworks-controls-palette-"));
    try {
      const bundle = await build({
        stdin: {
          resolveDir: fileURLToPath(new URL("../", import.meta.url)),
          loader: "tsx",
          contents: `
            import React from "react";
            import { createRoot } from "react-dom/client";
            import { APPEARANCE_PALETTE_OPTIONS, applyAppearance } from "./src/theme";
            import Button from "./src/components/Button";
            import Input from "./src/components/Input";
            import Toggle from "./src/components/Toggle";
            import SegmentedControl from "./src/components/SegmentedControl";
            import "./src/styles/tokens.css";
            import "./src/App.css";
            const noop = () => {};
            const style = selector => getComputedStyle(document.querySelector(selector));
            const paint = selector => {
              const s = style(selector);
              return [s.backgroundColor, s.color, s.borderTopColor];
            };
            const probeColor = value => {
              const probe = document.querySelector("#palette-probe");
              probe.style.color = value;
              return getComputedStyle(probe).color;
            };
            const color = token => probeColor("var(--" + token + ")");
            const paintContext = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
            const luminance = color => {
              paintContext.fillStyle = color;
              paintContext.fillRect(0, 0, 1, 1);
              const [r, g, b] = [...paintContext.getImageData(0, 0, 1, 1).data].slice(0, 3).map(channel => {
                const value = channel / 255;
                return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
              });
              return 0.2126 * r + 0.7152 * g + 0.0722 * b;
            };
            const contrast = (first, second) => {
              const a = luminance(first);
              const b = luminance(second);
              return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
            };
            window.fixture = {
              palettes: APPEARANCE_PALETTE_OPTIONS.map(option => option.id),
              apply: (palette, mode) => applyAppearance({
                palette, mode, resolvedTheme: mode, terminalFollowsLightMode: false,
              }),
              sample: selectors => ({
                appearance: [document.documentElement.dataset.palette, document.documentElement.dataset.theme],
                colors: {
                  secondaryLabel: color("secondary-button-foreground"),
                  secondaryAccentExpected: probeColor(
                    "light-dark(color-mix(in srgb, var(--accent) 50%, var(--text-primary)), color-mix(in srgb, var(--accent) 62%, var(--text-primary)))",
                  ),
                  secondaryHover: probeColor("color-mix(in srgb, var(--text-primary) 5%, var(--surface-3))"),
                  ...Object.fromEntries(Object.entries({
                    focus: "accent-focus", accent: "accent", accentBg: "accent-bg", onAccent: "text-on-accent",
                    accentStrong: "accent-strong", surface0: "surface-0", surface2: "surface-2",
                    surface3: "surface-3", surfaceActive: "surface-active", textPrimary: "text-primary",
                    textSecondary: "text-secondary", textMuted: "text-muted", border: "border-default", ok: "state-ok",
                    okBg: "state-ok-bg", warn: "state-warn", warnBg: "state-warn-bg",
                    attention: "attention-needs-you", error: "state-error", errorBg: "state-error-bg",
                  }).map(([name, token]) => [name, color(token)])),
                },
                outlines: Object.fromEntries(selectors.map(selector => {
                  const s = style(selector);
                  return [selector, [s.outlineColor, s.outlineStyle, s.outlineWidth, s.outlineOffset]];
                })),
                controls: {
                  primary: paint(".ui-button--primary"),
                  secondary: paint(".ui-button--secondary"),
                  settingsSecondary: paint(".settings-modal .ui-button--secondary"),
                  disabledSecondary: paint(".ui-button--secondary:disabled"),
                  ghost: paint(".ui-button--ghost"),
                  input: paint(".ui-input"),
                  inputBorder: [style(".ui-input").borderTopStyle, style(".ui-input").borderTopWidth],
                  hoverInput: paint("#hover-input"),
                  disabledInput: paint("#disabled-input"),
                  disabledInputState: [style("#disabled-input").opacity, style("#disabled-input").cursor],
                  settingsCards: [
                    style(".hotkey-list").backgroundColor,
                    style(".retention-list").backgroundColor,
                    style(".updates-details").backgroundColor,
                    style(".provider-card").backgroundColor,
                  ],
                  settingsConfigHeaderHover: style(".settings-config-item-header").backgroundColor,
                  shellHeaderHover: paint(".shell-region-header button[data-test='shell-btn-hover']"),
                  shellHeaderDisabledHover: paint(".shell-region-header button[data-test='shell-btn-disabled']"),
                  shellHeaderDisabledState: [
                    style(".shell-region-header button[data-test='shell-btn-disabled']").opacity,
                    style(".shell-region-header button[data-test='shell-btn-disabled']").cursor,
                  ],
                  shellHeaderAriaDisabledHover: paint(".shell-region-header button[data-test='shell-btn-aria-disabled']"),
                  shellHeaderAriaDisabledState: [
                    style(".shell-region-header button[data-test='shell-btn-aria-disabled']").opacity,
                    style(".shell-region-header button[data-test='shell-btn-aria-disabled']").cursor,
                  ],
                  recommendationFix: paint(".recommendation-fix"),
                  recommendationDismissDisabled: paint(".recommendation-dismiss:disabled"),
                  recommendationDismissDisabledState: [
                    style(".recommendation-dismiss:disabled").opacity,
                    style(".recommendation-dismiss:disabled").cursor,
                  ],
                  recommendationExpandDisabled: paint(".recommendation-expand:disabled"),
                  recommendationExpandDisabledState: [
                    style(".recommendation-expand:disabled").opacity,
                    style(".recommendation-expand:disabled").cursor,
                  ],
                  recommendationsActiveTabHover: paint(".recommendations-tab--active"),
                  titlebarSettings: paint(".titlebar-settings-button"),
                  gitDisabledHover: paint(".git-changes button[data-test='git-btn-disabled']"),
                  gitDisabledState: [
                    style(".git-changes button[data-test='git-btn-disabled']").opacity,
                    style(".git-changes button[data-test='git-btn-disabled']").cursor,
                  ],
                  gitModeActiveHover: paint(".git-changes-mode button[aria-pressed='true']"),
                  reviewStepActiveHover: paint(".review-actions .review-step-switcher button[aria-pressed='true']"),
                  reviewDisabledHover: paint(".review-actions button[data-test='review-btn-disabled']"),
                  reviewDisabledState: [
                    style(".review-actions button[data-test='review-btn-disabled']").opacity,
                    style(".review-actions button[data-test='review-btn-disabled']").cursor,
                  ],
                  recommendationImpact: [
                    paint(".recommendation-impact--high").slice(0, 2),
                    paint(".recommendation-impact--medium").slice(0, 2),
                    paint(".recommendation-impact--low").slice(0, 2),
                  ],
                  recommendationOriginMarginLeft: style(".recommendation-origin").marginLeft,
                  healthy: style(".ui-toggle--healthy").backgroundColor,
                  off: style(".ui-toggle--off").backgroundColor,
                  warning: style(".ui-toggle--needs-you").backgroundColor,
                  error: style(".ui-toggle--error").backgroundColor,
                  selected: paint(".ui-segmented-option--active"),
                },
                contrasts: {
                  secondaryLabel: contrast(...paint(".ui-button--secondary").slice(0, 2)),
                  secondaryHoverLabel: contrast(...paint(".settings-modal .ui-button--secondary").slice(0, 2)),
                  secondaryBoundary: contrast(paint(".ui-button--secondary")[2], color("surface-2")),
                  settingsCardText: contrast(style(".provider-card").backgroundColor, color("text-primary")),
                  settingsCardSecondary: contrast(style(".hotkey-list").backgroundColor, color("text-secondary")),
                  shellHeaderHover: contrast(...paint(".shell-region-header button[data-test='shell-btn-hover']").slice(0, 2)),
                  recommendationFix: contrast(...paint(".recommendation-fix").slice(0, 2)),
                  titlebarSettings: contrast(...paint(".titlebar-settings-button").slice(0, 2)),
                },
                states: {
                  inputLabel: document.querySelector(".ui-input").labels[0].textContent,
                  ghostName: document.querySelector(".ui-button--ghost").getAttribute("aria-label"),
                  disabled: document.querySelector(".ui-button:disabled").disabled,
                  switchChecked: document.querySelector(".ui-toggle--healthy").getAttribute("aria-checked"),
                  switchName: document.querySelector(".ui-toggle--healthy").getAttribute("aria-label"),
                  switchDescription: document.getElementById(document.querySelector(".ui-toggle--healthy").getAttribute("aria-describedby")).querySelector(".ui-toggle-status-text").textContent,
                  offChecked: document.querySelector(".ui-toggle--off").getAttribute("aria-checked"),
                  selected: document.querySelector(".ui-segmented-option--active").getAttribute("aria-checked"),
                  selectedTabIndex: document.querySelector(".ui-segmented-option--active").tabIndex,
                  unselected: document.querySelector(".ui-segmented-option:not(.ui-segmented-option--active)").getAttribute("aria-checked"),
                  unselectedTabIndex: document.querySelector(".ui-segmented-option:not(.ui-segmented-option--active)").tabIndex,
                  radioGroupName: document.querySelector("[role=radiogroup]").getAttribute("aria-label"),
                },
                toastRackTop: Number.parseFloat(style(".toast-rack").top),
              }),
            };
            createRoot(document.getElementById("root")).render(<>
              <Button variant="primary">Save</Button>
              <Button variant="secondary">Cancel</Button>
              <div className="settings-modal">
                <Button variant="secondary">Refresh</Button>
                <div className="hotkey-list"><div className="hotkey-row">Hotkey</div></div>
                <div className="retention-list"><div className="retention-row">Retention</div></div>
                <dl className="updates-details"><div><dt>Version</dt><dd>1.0.0</dd></div></dl>
                <div className="provider-card"><h3>Provider</h3></div>
                <div className="settings-config-item-header"><span>Coding tool</span></div>
              </div>
              <div className="shell-region-header">
                <button type="button" data-test="shell-btn-hover">Refresh</button>
                <button type="button" data-test="shell-btn-disabled" disabled>Disabled</button>
                <button type="button" data-test="shell-btn-aria-disabled" aria-disabled="true">Aria disabled</button>
              </div>
              <div className="recommendations-panel">
                <div className="recommendations-tabs">
                  <button type="button" className="recommendations-tab recommendations-tab--active">Analysis</button>
                </div>
                <article className="recommendation-card">
                  <span className="recommendation-origin recommendation-origin--analysis">Analysis</span>
                  <span className="recommendation-impact recommendation-impact--high">High impact</span>
                  <span className="recommendation-impact recommendation-impact--medium">Medium impact</span>
                  <span className="recommendation-impact recommendation-impact--low">Low impact</span>
                  <button type="button" className="recommendation-fix">Fix with AI</button>
                  <button type="button" className="recommendation-dismiss" disabled>Dismiss</button>
                  <button type="button" className="recommendation-expand" disabled>Details</button>
                </article>
              </div>
              <div className="toast-rack" />
              <button type="button" className="titlebar-settings-button">Settings</button>
              <div className="git-changes">
                <button type="button" data-test="git-btn-disabled" disabled>Refresh</button>
                <div className="git-changes-mode">
                  <button type="button" aria-pressed="true">Unified</button>
                </div>
              </div>
              <div className="review-actions">
                <div className="review-step-switcher">
                  <button type="button" aria-pressed="true">Plan</button>
                </div>
                <button type="button" data-test="review-btn-disabled" disabled>Copy</button>
              </div>
              <Button variant="ghost" ariaLabel="Dismiss">×</Button>
              <Button disabled>Unavailable</Button>
              <Input label="Retention days" value="7" onChange={noop}/>
              <Input id="hover-input" label="Hover input" value="7" onChange={noop}/>
              <Input id="disabled-input" label="Disabled input" value="7" disabled onChange={noop}/>
              <Toggle checked label="Provider" statusDescription="Connected" statusGlyph="healthy" visualState="healthy" onChange={noop}/>
              <Toggle checked={false} label="Off" onChange={noop}/>
              <Toggle checked label="Warning" visualState="needs-you" onChange={noop}/>
              <Toggle checked label="Error" visualState="error" onChange={noop}/>
              <SegmentedControl label="Appearance" options={[{id:"light",label:"Light"},{id:"dark",label:"Dark"}]} value="light" onChange={noop}/>
              <span id="palette-probe" hidden/>
            </>);
          `,
        },
        bundle: true, write: false, outdir: directory, format: "iife", platform: "browser",
        define: { "process.env.NODE_ENV": '"development"' },
      });
      const appHtml = readFileSync(new URL("../index.html", import.meta.url), "utf8");
      const csp = appHtml.match(/<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i)?.[0];
      assert.ok(csp);
      // The matrix checks steady-state paint. A hidden window may suspend
      // color transitions, so disable only those transitions in this fixture.
      const css = bundle.outputFiles.find(file => file.path.endsWith(".css")).text;
      writeFileSync(join(directory, "fixture.css"), css + "\n.ui-toggle, .ui-segmented-option { transition: none; }");
      writeFileSync(join(directory, "fixture.js"), bundle.outputFiles.find(file => file.path.endsWith(".js")).text);
      writeFileSync(join(directory, "index.html"), '<!DOCTYPE html><html><head>' + csp + '<link rel="stylesheet" href="fixture.css"></head><body><div id="root"></div><script src="fixture.js"></script></body></html>');

      const env = { ...process.env, ORKWORKS_CONTROLS_PALETTE_DIR: directory };
      delete env.ELECTRON_RUN_AS_NODE;
      const electron = require("electron");
      const headless = process.platform === "linux" && !env.DISPLAY;
      const args = [fileURLToPath(import.meta.url)];
      if (process.platform === "linux") args.unshift("--no-sandbox");
      if (headless) args.unshift("-a", electron);
      const result = await runShellSubprocess(headless ? "xvfb-run" : electron, args, { env });
      assertShellSubprocess(result);
      const passed = result.stderr.indexOf("[shell-fixture] palette assertions passed");
      assert.ok(passed >= 0, "missing palette completion marker");
      // Exclude teardown so window destruction cannot stand in for renderer work.
      const duringChecks = classifyShellSubprocessTimeout({
        lifecycle: result.lifecycle,
        stderr: result.stderr.slice(0, passed),
      });
      assert.equal(duringChecks.markers.startup, true);
      assert.equal(duringChecks.boundary, "renderer-work-watchdog");
      assert.equal(classifyShellSubprocessTimeout(result).boundary, "post-quit-marker-watchdog");
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
