import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import * as React from "react";

const require = createRequire(import.meta.url);
const compiledModal = await build({
  stdin: {
    contents: 'export { default } from "./src/components/SettingsModal"; export { applyAppearance, applyMainProcessAppearance } from "./src/theme";',
    resolveDir: fileURLToPath(new URL("../", import.meta.url)),
  },
  bundle: true, write: false, platform: "node", format: "cjs", packages: "external",
});

const EXPANDABLE_COMPONENTS = new Set(["AppearanceSettingsSection", "SegmentedControl", "Toggle"]);

function expand(node) {
  if (Array.isArray(node)) return node.flatMap(expand);
  if (!node || typeof node !== "object") return [];
  if (typeof node.type === "function") {
    if (EXPANDABLE_COMPONENTS.has(node.type.name)) {
      return expand(node.type(node.props));
    }
    return [node, ...expand(node.props?.children)];
  }
  return [node, ...expand(node.props?.children)];
}

function text(tree) {
  if (Array.isArray(tree)) return tree.map(text).join("");
  if (tree && typeof tree === "object") return text(tree.props?.children);
  return tree == null || typeof tree === "boolean" ? "" : String(tree);
}

async function createAppearanceModalFixture(t, { initialAppearance, saveAppearanceImpl, getInitialAppearanceImpl, osPrefersDark = true, initialSection = "appearance", recoveryFlags = {}, retrySettingsRecoveryImpl } = {}) {
  const savedPayloads = [];
  const verifyCalls = [];
  const onSavedCalls = [];
  const rootProps = new Map();
  const fakeRoot = {
    dataset: {},
    style: {
      setProperty: (key, value) => { rootProps.set(key, value); },
    },
  };

  const prevWindow = globalThis.window;
  const prevDocument = globalThis.document;
  globalThis.document = { documentElement: fakeRoot };
  globalThis.window = {
    addEventListener() {},
    removeEventListener() {},
    matchMedia: () => ({ matches: osPrefersDark }),
    orkworks: {
      ...(getInitialAppearanceImpl ? { getInitialAppearance: getInitialAppearanceImpl } : {}),
      retrySettingsRecovery: async () => retrySettingsRecoveryImpl
        ? retrySettingsRecoveryImpl()
        : Object.fromEntries(Object.entries(props.initialSettings).filter(([key]) => key !== "settingsRecoveryRequired" && key !== "providerSettingsRestorePending")),
      saveAppearance: async (next) => {
        savedPayloads.push(next);
        if (saveAppearanceImpl) return saveAppearanceImpl(next);
        const resolvedTheme = next.mode === "light" ? "light" : next.mode === "dark" ? "dark" : (osPrefersDark ? "dark" : "light");
        return {
          ok: true,
          settings: { ...props.initialSettings, appearance: structuredClone(next) },
          resolved: { ...next, resolvedTheme },
        };
      },
      getHarnessIntegrationStatus: async () => ({ ok: true, status: { harnessId: "codex", enabled: false, toolDetected: true, registration: "absent", ownership: "none", activation: "inactive", coverage: "none", diagnostics: [], confirmation: null } }),
      getGroupedHarnessIntegrationStatus: async () => ({ ok: true, group: { key: { adapterId: "codex", targetId: "codex" }, consumers: [], status: { harnessId: "codex", enabled: false, toolDetected: true, registration: "absent", ownership: "none", activation: "inactive", coverage: "none", diagnostics: [], confirmation: null } } }),
      verifyPeonProvider: async (...args) => {
        verifyCalls.push(args);
        throw Error("synthetic verification unavailable");
      },
      getAppliedPeonProvider: async () => ({ provider: null, model: null, reasoningEffort: null, ollamaBaseUrl: null, appliedAt: null, connectionRevision: 0 }),
    },
  };

  const hotkeys = { newSession: "Ctrl+N", toggleSessionsPanel: "Ctrl+1", toggleDetailPanel: "Ctrl+2", toggleTerminalPanel: "Ctrl+3", toggleRecommendationsPanel: "Ctrl+5", resetLayout: null };
  const props = {
    initialSection,
    initialSettings: {
      version: 1,
      ...recoveryFlags,
      appearance: initialAppearance ?? { mode: "dark", palette: "phosphor", terminalFollowsLightMode: false },
      hotkeys,
      defaultHotkeys: hotkeys,
      retention: { version: 2, autoArchiveAfterDays: 7, autoArchiveActiveSessions: true, deleteArchivedAfterDays: 30 },
      debug: { showSessionIds: false, rendererHealthLogMs: 0 },
      providers: { version: 2, revision: 0, peonModel: null, ollamaBaseUrl: "http://localhost:11434", providers: [] },
    },
    currentWorkspacePath: "/workspace",
    updateStatus: null,
    updateCurrentVersion: null,
    updateChannel: null,
    onCheckForUpdates() {},
    onDownloadUpdate() {},
    harnesses: [],
    documentRevision: null,
    onRefreshHarnesses: async () => ({ documentRevision: null, harnesses: [] }),
    activeHarnessIds: [],
    providerRuntime: null,
    onSectionChange() {},
    onClose() {},
    onSaved(settings) { onSavedCalls.push(settings); },
    onSaveDesktopSessionNotifications: async () => {},
    onSaveActiveHarnesses: async () => ({ activeHarnesses: { outcome: "persisted" }, integrations: {} }),
  };

  let values = [], dependencies = [], cleanups = [], effects = [];
  let stateIndex = 0, effectIndex = 0;
  const useEffect = (callback, deps) => {
    const index = effectIndex++;
    const previous = dependencies[index];
    if (!previous || !deps || deps.length !== previous.length || deps.some((v, i) => !Object.is(v, previous[i]))) {
      dependencies[index] = deps;
      effects.push(() => { cleanups[index]?.(); cleanups[index] = callback() || undefined; });
    }
  };
  const reactStub = {
    ...React,
    useState(initial) {
      const index = stateIndex++;
      if (!(index in values)) values[index] = typeof initial === "function" ? initial() : initial;
      const mountedValues = values;
      return [values[index], (next) => { mountedValues[index] = typeof next === "function" ? next(mountedValues[index]) : next; }];
    },
    useRef(initial) {
      const index = stateIndex++;
      if (!(index in values)) values[index] = { current: initial };
      return values[index];
    },
    useCallback: (fn) => fn,
    useId: () => "appearance-test-id",
    useEffect,
  };
  const mod = { exports: {} };
  const customRequire = (id) => (id === "react" ? reactStub : require(id));
  new Function("require", "module", "exports", compiledModal.outputFiles[0].text)(customRequire, mod, mod.exports);
  const SettingsModal = mod.exports.default;
  const appearance = props.initialSettings.appearance;
  const resolvedTheme = appearance.mode === "system" ? (osPrefersDark ? "dark" : "light") : appearance.mode;
  mod.exports.applyAppearance({ ...appearance, resolvedTheme });

  let tree;
  function render() {
    stateIndex = 0;
    effectIndex = 0;
    tree = SettingsModal(props);
    while (effects.length) effects.shift()();
    return tree;
  }

  t.after(() => {
    for (const cleanup of cleanups) cleanup?.();
    globalThis.window = prevWindow;
    globalThis.document = prevDocument;
  });

  render();

  return {
    render,
    receiveMainAppearance: mod.exports.applyMainProcessAppearance,
    reopen() {
      expand(render()).find((el) => el.props?.["aria-label"] === "Close settings").props.onClick();
      for (const cleanup of cleanups) cleanup?.();
      values = [];
      dependencies = [];
      cleanups = [];
      effects = [];
      render();
    },
    fakeRoot,
    rootProps,
    savedPayloads,
    verifyCalls,
    onSavedCalls,
    allNodes: () => expand(render()),
    radioByLabel: (label) => expand(render()).find((el) => el.props?.role === "radio" && text(el).trim().startsWith(label)),
    paletteCard: (id) => expand(render()).find((el) => el.props?.["data-palette-option"] === id),
    terminalToggle: () => expand(render()).find((el) => el.props?.role === "switch" && el.props?.["aria-label"] === "Match terminal to Light mode"),
    statusText: () => {
      const status = expand(render()).find((el) => el.type === "output" || el.props?.role === "status" || el.props?.role === "alert");
      return status ? { role: status.type === "output" ? "status" : status.props.role, text: text(status).trim() } : null;
    },
  };
}

test("Appearance settings renders mode control, all 8 palette swatches, and terminal light-mode toggle", async (t) => {
  const view = await createAppearanceModalFixture(t);
  for (const mode of ["System", "Light", "Dark"]) {
    assert.ok(view.radioByLabel(mode), `expected mode radio ${mode}`);
  }
  for (const palette of ["phosphor", "primer", "tokyo-night", "nord", "gruvbox", "catppuccin", "dracula", "high-contrast"]) {
    assert.ok(view.paletteCard(palette), `expected palette card ${palette}`);
  }
  assert.equal(view.paletteCard("phosphor").props["aria-checked"], true);
  assert.equal(view.terminalToggle().props["aria-checked"], false);
});

test("changing mode, palette, and terminal light toggle updates DOM, terminal vars, and persists", async (t) => {
  const view = await createAppearanceModalFixture(t);

  view.radioByLabel("Light").props.onClick();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(view.fakeRoot.dataset.theme, "light");
  assert.equal(view.fakeRoot.dataset.terminalTheme, "dark");
  assert.equal(view.statusText()?.text, "Saved");

  view.paletteCard("dracula").props.onClick();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(view.fakeRoot.dataset.palette, "dracula");
  assert.equal(view.rootProps.get("--term-bg"), "#282a36");

  view.terminalToggle().props.onClick();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(view.fakeRoot.dataset.terminalTheme, "light");
  assert.equal(view.rootProps.get("--term-bg"), "#f8f8f2");
  assert.deepEqual(view.savedPayloads.at(-1), {
    mode: "light",
    palette: "dracula",
    terminalFollowsLightMode: true,
  });
});

test("ArrowRight keyboard navigation advances mode selection and moves focus", async (t) => {
  const view = await createAppearanceModalFixture(t, {
    initialAppearance: { mode: "system", palette: "phosphor", terminalFollowsLightMode: false },
  });
  let focusedIndex = -1;
  const fakeGroup = {
    querySelectorAll: () => [0, 1, 2].map((i) => ({ focus: () => { focusedIndex = i; } })),
  };
  let prevented = false;
  view.radioByLabel("System").props.onKeyDown({
    key: "ArrowRight",
    preventDefault: () => { prevented = true; },
    currentTarget: { parentElement: fakeGroup },
  });
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(prevented, true);
  assert.equal(focusedIndex, 1);
  assert.equal(view.savedPayloads.at(-1).mode, "light");
});

test("palette keyboard navigation moves focus and saves the selected palette", async (t) => {
  const view = await createAppearanceModalFixture(t);
  const paletteIds = ["phosphor", "primer", "tokyo-night", "nord", "gruvbox", "catppuccin", "dracula", "high-contrast"];
  let focused;
  const group = {
    querySelectorAll: () => paletteIds.map((id) => ({ focus: () => { focused = id; } })),
  };
  let selected = "phosphor";
  for (const [key, expected] of [
    ["ArrowRight", "primer"],
    ["End", "high-contrast"],
    ["ArrowDown", "phosphor"],
    ["ArrowUp", "high-contrast"],
    ["ArrowLeft", "dracula"],
    ["Home", "phosphor"],
  ]) {
    let prevented = false;
    view.paletteCard(selected).props.onKeyDown({
      key,
      currentTarget: { parentElement: group },
      preventDefault: () => { prevented = true; },
    });
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(prevented, true, key);
    assert.equal(focused, expected, key);
    assert.equal(view.savedPayloads.at(-1).palette, expected, key);
    assert.equal(view.paletteCard(expected).props["aria-checked"], true, key);
    assert.equal(view.paletteCard(expected).props.tabIndex, 0, key);
    assert.equal(view.paletteCard(selected).props.tabIndex, -1, key);
    selected = expected;
  }
});

test("rejected appearance save reverts UI state and DOM attributes and reports an alert", async (t) => {
  const view = await createAppearanceModalFixture(t, {
    initialAppearance: { mode: "dark", palette: "nord", terminalFollowsLightMode: false },
    saveAppearanceImpl: async () => { throw new Error("disk full"); },
  });

  view.paletteCard("gruvbox").props.onClick();
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();

  assert.equal(view.paletteCard("nord").props["aria-checked"], true);
  assert.equal(view.paletteCard("gruvbox").props["aria-checked"], false);
  assert.equal(view.fakeRoot.dataset.palette, "nord");
  assert.equal(view.fakeRoot.dataset.theme, "dark");
  assert.deepEqual(view.statusText(), {
    role: "alert",
    text: "Appearance settings could not be saved.",
  });
});

test("closing Settings while an appearance save is in flight still rolls back DOM on rejection", async (t) => {
  let rejectSave;
  const view = await createAppearanceModalFixture(t, {
    initialAppearance: { mode: "dark", palette: "primer", terminalFollowsLightMode: false },
    saveAppearanceImpl: () => new Promise((_resolve, reject) => { rejectSave = reject; }),
  });

  view.paletteCard("dracula").props.onClick();
  assert.equal(view.fakeRoot.dataset.palette, "dracula");

  // Simulate closing Settings (Close button invokes discardDraftsAndClose -> invalidateAsyncState).
  const closeButton = view.allNodes().find((el) => el.props?.["aria-label"] === "Close settings");
  assert.ok(closeButton, "expected Close settings button");
  closeButton.props.onClick();

  rejectSave(new Error("write failed"));
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();

  assert.equal(
    view.fakeRoot.dataset.palette,
    "primer",
    "global DOM palette must roll back even if the modal closed before save rejection",
  );
  assert.equal(view.fakeRoot.dataset.theme, "dark");
});

test("save failure after an earlier persisted save restores the complete authoritative appearance", async (t) => {
  let authoritative = {
    mode: "dark",
    palette: "phosphor",
    terminalFollowsLightMode: false,
    resolvedTheme: "dark",
  };
  const pending = [];
  const view = await createAppearanceModalFixture(t, {
    initialAppearance: { mode: "dark", palette: "phosphor", terminalFollowsLightMode: false },
    getInitialAppearanceImpl: () => ({ ...authoritative }),
    saveAppearanceImpl: (next) => new Promise((resolve, reject) => {
      pending.push({ next, resolve, reject });
    }),
  });

  // Two changes queued before closing Settings: Phosphor -> Primer -> Nord.
  view.paletteCard("primer").props.onClick();
  view.paletteCard("nord").props.onClick();
  assert.equal(view.fakeRoot.dataset.palette, "nord");

  const closeButton = view.allNodes().find((el) => el.props?.["aria-label"] === "Close settings");
  assert.ok(closeButton, "expected Close settings button");
  closeButton.props.onClick();

  // First save (Primer) succeeds in main and updates authoritative appearance.
  authoritative = { ...pending[0].next, resolvedTheme: "dark" };
  pending[0].resolve({
    ok: true,
    settings: { appearance: pending[0].next },
    resolved: { ...authoritative },
  });
  await Promise.resolve();
  await Promise.resolve();

  // Second save (Nord) fails: renderer must roll back to Primer (authoritative), not stale Phosphor.
  pending[1].reject(new Error("disk write failed"));
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();

  assert.equal(
    view.fakeRoot.dataset.palette,
    "primer",
    "rollback must use the complete authoritative appearance rather than stale savedSettingsRef",
  );
  assert.equal(view.fakeRoot.dataset.theme, "dark");
});


test("a save that finishes after reopening Settings updates the controls and next payload", async (t) => {
  const pending = [];
  const view = await createAppearanceModalFixture(t, {
    saveAppearanceImpl: (next) => new Promise((resolve) => pending.push({ next, resolve })),
  });

  view.paletteCard("primer").props.onClick();
  view.reopen();
  const first = pending[0];
  first.resolve({ ok: true, settings: { appearance: first.next }, resolved: { ...first.next, resolvedTheme: "dark" } });
  await new Promise(setImmediate);

  assert.equal(view.paletteCard("primer").props["aria-checked"], true);
  view.radioByLabel("Light").props.onClick();
  const second = pending[1];
  assert.deepEqual(second.next, { mode: "light", palette: "primer", terminalFollowsLightMode: false });
  view.receiveMainAppearance({ ...first.next, resolvedTheme: "dark" });
  assert.equal(view.fakeRoot.dataset.theme, "light", "an earlier main-process update cannot overwrite the pending preview");
  second.resolve({ ok: true, settings: { appearance: second.next }, resolved: { ...second.next, resolvedTheme: "light" } });
  await new Promise(setImmediate);
});

test("a rejected save from a closed modal cannot roll back a newer preview", async (t) => {
  const pending = [];
  const view = await createAppearanceModalFixture(t, {
    saveAppearanceImpl: (next) => new Promise((resolve, reject) => pending.push({ next, resolve, reject })),
  });

  view.paletteCard("primer").props.onClick();
  view.reopen();
  view.paletteCard("nord").props.onClick();
  pending[0].reject(new Error("first write failed"));
  await new Promise(setImmediate);

  assert.equal(view.fakeRoot.dataset.palette, "nord");
  const second = pending[1];
  second.resolve({ ok: true, settings: { appearance: second.next }, resolved: { ...second.next, resolvedTheme: "dark" } });
  await new Promise(setImmediate);
});

test("settings recovery banner disables desktop preference controls but lets the user reach authority recovery and retry", async t => {
  const view = await createAppearanceModalFixture(t, { recoveryFlags: {settingsRecoveryRequired:true} });
  const content = view.allNodes().find(el => el.type === "fieldset" && el.props.className?.includes("settings-content"));
  assert.equal(content.props.disabled, true);
  assert.equal(view.verifyCalls.length, 0);
  assert.match(view.statusText().text, /Desktop preference writes are paused/);
  const recommendations = view.allNodes().find(el => el.type === "button" && text(el) === "Recommendations");
  recommendations.props.onClick();
  const authorityContent = view.allNodes().find(el => el.type === "fieldset" && el.props.className?.includes("settings-content"));
  assert.equal(authorityContent.props.disabled, false);
  const retry = view.allNodes().find(el => text(el) === "Retry settings recovery" && typeof el.props?.onClick === "function");
  assert.ok(retry);
  retry.props.onClick();
  await new Promise(setImmediate);
  assert.ok(view.onSavedCalls.length > 0);
  assert.equal(view.onSavedCalls.at(-1).settingsRecoveryRequired, undefined);
});

test("committed recovery with pending provider sync offers retry without disabling unrelated desktop preferences", async t => {
  const view = await createAppearanceModalFixture(t, { recoveryFlags: {providerSettingsRestorePending:true} });
  const content = view.allNodes().find(el => el.type === "fieldset" && el.props.className?.includes("settings-content"));
  assert.equal(content.props.disabled, false);
  assert.equal(view.verifyCalls.length, 0);
  assert.match(view.statusText().text, /provider settings have not finished restoring/i);
  const providers = view.allNodes().find(el => el.type === "button" && text(el) === "Model providers");
  providers.props.onClick();
  const providerContent = view.allNodes().find(el => el.type === "fieldset" && el.props.className?.includes("settings-content"));
  assert.equal(providerContent.props.disabled, true);
});
