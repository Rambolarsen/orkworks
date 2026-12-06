import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import {
  extractWorkspaceFolderName,
  getWorkspacePickerConnectingCopy,
  nextPendingWorkspacePath,
  shouldShowWorkspacePickerConnecting,
} from "../src/workspacePickerState.ts";
import type { BackendStatus } from "../src/backendPollingGate.ts";
import type { BackendLifecycleEvent } from "../src/orkworksWindow.d.ts";

const require = createRequire(import.meta.url);

async function loadConnectingComponent() {
  const result = await build({
    stdin: {
      contents: 'export { WorkspacePickerConnecting } from "./src/components/WorkspacePickerConnecting";',
      resolveDir: fileURLToPath(new URL("../", import.meta.url)),
    },
    bundle: true,
    write: false,
    platform: "node",
    format: "cjs",
    packages: "external",
  });
  const mod = { exports: {} as Record<string, unknown> };
  const fn = new Function("require", "module", "exports", result.outputFiles[0].text);
  fn(require, mod, mod.exports);
  return mod.exports.WorkspacePickerConnecting as React.ComponentType<{ pendingWorkspacePath: string | null }>;
}

test("extractWorkspaceFolderName handles POSIX, Windows, trailing slashes, and empty values", () => {
  assert.equal(extractWorkspaceFolderName("/Users/dev/orkworks"), "orkworks");
  assert.equal(extractWorkspaceFolderName("/Users/dev/orkworks/"), "orkworks");
  assert.equal(extractWorkspaceFolderName("C:\\Users\\froma\\source\\repos\\orkworks"), "orkworks");
  assert.equal(extractWorkspaceFolderName("C:\\Users\\froma\\source\\repos\\orkworks\\\\"), "orkworks");
  assert.equal(extractWorkspaceFolderName("orkworks"), "orkworks");
  assert.equal(extractWorkspaceFolderName("/"), "/");
  assert.equal(extractWorkspaceFolderName(""), null);
  assert.equal(extractWorkspaceFolderName("   "), null);
  assert.equal(extractWorkspaceFolderName(null), null);
  assert.equal(extractWorkspaceFolderName(undefined), null);
});

test("getWorkspacePickerConnectingCopy personalizes the headline when a pending path is known", () => {
  assert.deepEqual(getWorkspacePickerConnectingCopy("/Users/dev/orkworks"), {
    headline: "Opening orkworks…",
    subtitle: "Starting local sidecar and restoring workspace…",
  });
  assert.deepEqual(getWorkspacePickerConnectingCopy("C:\\repos\\alpha\\"), {
    headline: "Opening alpha…",
    subtitle: "Starting local sidecar and restoring workspace…",
  });
  assert.deepEqual(getWorkspacePickerConnectingCopy(null), {
    headline: "Connecting to OrkWorks…",
    subtitle: "Starting local sidecar and restoring workspace…",
  });
  assert.deepEqual(getWorkspacePickerConnectingCopy("   "), {
    headline: "Connecting to OrkWorks…",
    subtitle: "Starting local sidecar and restoring workspace…",
  });
});

test("shouldShowWorkspacePickerConnecting only activates while connecting without a switch diagnostic", () => {
  assert.equal(shouldShowWorkspacePickerConnecting("connecting…", null), true);
  assert.equal(shouldShowWorkspacePickerConnecting("connecting…", "Failed to open workspace"), false);

  const nonConnecting: BackendStatus[] = ["picker", "connected", "unreachable", "exhausted", "unresolved"];
  for (const status of nonConnecting) {
    assert.equal(shouldShowWorkspacePickerConnecting(status, null), false, status);
    assert.equal(shouldShowWorkspacePickerConnecting(status, "Failure"), false, status);
  }
});

test("nextPendingWorkspacePath preserves path while connecting and clears on ready, picker, unresolved, or error", () => {
  const path = "C:\\repos\\orkworks";
  const preserveStates: BackendLifecycleEvent["state"][] = ["opening", "closing", "starting", "retrying"];
  for (const state of preserveStates) {
    assert.equal(nextPendingWorkspacePath(path, state), path, state);
  }

  const clearStates: BackendLifecycleEvent["state"][] = ["ready", "picker", "unresolved", "failed", "exhausted"];
  for (const state of clearStates) {
    assert.equal(nextPendingWorkspacePath(path, state), null, state);
  }
});

test("WorkspacePickerConnecting renders accessible connecting markup with bar, spinner, headline, and subtitle", async () => {
  const WorkspacePickerConnecting = await loadConnectingComponent();

  const knownHtml = renderToStaticMarkup(
    React.createElement(WorkspacePickerConnecting, { pendingWorkspacePath: "C:\\Users\\dev\\orkworks" }),
  );
  assert.match(knownHtml, /role="status"/);
  assert.match(knownHtml, /aria-live="polite"/);
  assert.match(knownHtml, /class="workspace-picker-connecting-bar"[^>]*aria-hidden="true"/);
  assert.match(knownHtml, /class="workspace-picker-connecting-spinner"[^>]*aria-hidden="true"/);
  assert.match(knownHtml, /Opening orkworks…/);
  assert.match(knownHtml, /Starting local sidecar and restoring workspace…/);

  const genericHtml = renderToStaticMarkup(
    React.createElement(WorkspacePickerConnecting, { pendingWorkspacePath: null }),
  );
  assert.match(genericHtml, /Connecting to OrkWorks…/);
  assert.match(genericHtml, /Starting local sidecar and restoring workspace…/);
});

test("App.css styles the workspace picker connecting view and alerts using semantic tokens and reduced motion", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const start = css.indexOf(".workspace-picker-card--connecting");
  assert.notEqual(start, -1, "Expected .workspace-picker-card--connecting styles in App.css");
  const end = css.indexOf(".workspace-history-dropdown", start);
  assert.ok(end > start, "Expected connecting styles in workspace picker section");
  const section = css.slice(start, end);

  assert.match(section, /min-height:/);
  assert.match(section, /\.workspace-picker-connecting-bar/);
  assert.match(section, /\.workspace-picker-connecting-spinner/);
  assert.match(section, /\.workspace-picker-alerts/);
  assert.match(section, /\.workspace-picker-alert--warn/);
  assert.match(section, /\.workspace-picker-alert--error/);
  assert.match(section, /var\(--accent\)/);
  assert.match(section, /var\(--text-primary\)/);
  assert.match(section, /var\(--text-muted\)/);
  assert.match(section, /var\(--state-warn/);
  assert.match(section, /var\(--state-error/);
  assert.match(section, /@media\s*\(prefers-reduced-motion:\s*reduce\)/);
  assert.doesNotMatch(section, /#[0-9a-fA-F]{3,8}\b/, "Must use semantic tokens, not raw hex colors");
});
