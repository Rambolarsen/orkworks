import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.disableHardwareAcceleration();
  app.setPath("userData", process.env.ORKWORKS_CONTROLS_PALETTE_DIR + "/profile");
  app.whenReady().then(async () => {
    const win = new BrowserWindow({ show: false, width: 800, height: 600 });
    let exitCode = 0;
    try {
      await win.loadFile(process.env.ORKWORKS_CONTROLS_PALETTE_DIR + "/index.html");
      const evaluate = source => win.webContents.executeJavaScript(source);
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
        [".settings-modal .ui-button--secondary", "hover"],
        [".ui-button--secondary:disabled", "hover"],
      ]) {
        const { nodeId } = await win.webContents.debugger.sendCommand("DOM.querySelector", {
          nodeId: root.nodeId, selector,
        });
        assert.ok(nodeId, selector);
        await win.webContents.debugger.sendCommand("CSS.forcePseudoState", {
          nodeId, forcedPseudoClasses: [pseudoClass],
        });
      }

      for (const palette of palettes) {
        for (const mode of ["dark", "light"]) {
          await evaluate(`fixture.apply(${JSON.stringify(palette)}, ${JSON.stringify(mode)})`);
          const actual = await evaluate(`fixture.sample(${JSON.stringify(outlineSelectors)})`);
          const { colors, outlines, controls, contrasts, states, appearance } = actual;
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
      console.log("Rendered shared controls verified across all 16 palette/mode combinations.");
    } catch (error) {
      exitCode = 1;
      console.error(error);
    } finally {
      if (win.webContents.debugger.isAttached()) win.webContents.debugger.detach();
      win.destroy();
      app.exit(exitCode);
    }
  }).catch(error => { console.error(error); app.exit(1); });
} else {
  const { default: test } = await import("node:test");
  const { createRequire } = await import("node:module");
  const { mkdtempSync, readFileSync, writeFileSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const { build } = await import("esbuild");
  const { runShellSubprocess, assertShellSubprocess } = await import("./fixtures/shellSubprocess.mjs");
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
                    focus: "accent-focus", accentBg: "accent-bg", onAccent: "text-on-accent",
                    accentStrong: "accent-strong", surface0: "surface-0",
                    surface3: "surface-3", surfaceActive: "surface-active", textPrimary: "text-primary",
                    textSecondary: "text-secondary", border: "border-default", ok: "state-ok",
                    attention: "attention-needs-you", error: "state-error",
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
              }),
            };
            createRoot(document.getElementById("root")).render(<>
              <Button variant="primary">Save</Button>
              <Button variant="secondary">Cancel</Button>
              <div className="settings-modal">
                <Button variant="secondary">Refresh</Button>
              </div>
              <Button variant="ghost" ariaLabel="Dismiss">×</Button>
              <Button disabled>Unavailable</Button>
              <Input label="Retention days" value="7" onChange={noop}/>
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
      assertShellSubprocess(await runShellSubprocess(headless ? "xvfb-run" : electron, args, { env }));
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
