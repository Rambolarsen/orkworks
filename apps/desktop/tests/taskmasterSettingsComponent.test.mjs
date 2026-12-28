import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import * as React from "react";

const require = createRequire(import.meta.url);
const compile = (component) => build({
  entryPoints: [fileURLToPath(new URL(`../src/components/${component}.tsx`, import.meta.url))],
  bundle: true, write: false, platform: "node", format: "cjs", packages: "external",
});
const compiled = await compile("TaskmasterSettings");

// Drive this component's state/effect boundary without replacing its render,
// selection, save, or discovery logic. IPC is the external dependency.
async function fixture(t, {
  state = "ready",
  missing = false,
  enabledToolIds = ["codex", "claude-code"],
  effort,
  supportsEffort = false,
  provider = "codex",
  backgroundBrainAnalysis,
  automaticKnowledgeUpdates = true,
  workspacePath = "/workspace",
  pendingModels = null,
  model = " vendor/opaque model ",
  workspaceOverrides = { "/other": { enabled: false, contextLevel: "session_observations" } },
} = {}) {
  const settings = {
    enabled: true,
    ...(backgroundBrainAnalysis !== undefined ? { backgroundBrainAnalysis } : {}),
    selection: provider ? { provider, model, reasoningEffort: effort } : null,
    contextLevel: "workflow_context",
    excludedPaths: ["dist/**"],
    dailyEvaluationLimit: 8,
    minIntervalMinutes: 60,
    automaticKnowledgeUpdates,
    workspaceOverrides,
  };
  const providers = ["custom", "codex", "ollama", "claude-code"].map((id) => ({
    id,
    label: id === "codex" ? "Codex" : id === "claude-code" ? "Claude Code" : id,
    state: id === provider ? state : "ready",
    models: ["codex", "ollama"].includes(id) ? [] : ["static-model"],
    supportsReasoningEffort: id === "codex" ? supportsEffort : false,
  }));
  const status = {
    settings,
    effectiveSettings: settings,
    providers: missing ? [] : providers,
    remainingEvaluations: 8,
    analysisStatus: state,
    knowledgeVersion: null,
    lastEvaluatedAt: null,
    workspacePath,
    knowledgeUpdate: { version: null, lastSuccessfulUpdate: null, lastError: null },
  };
  let discovery = 0, modelRefresh = 0, runStatusCalls = 0, inferenceTrustCalls = 0;
  const refreshProviders = [];
  const saves = [];
  const dispatchedEvents = [];
  const previousWindow = globalThis.window;
  globalThis.window = {
    setInterval: () => 1,
    clearInterval: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: (event) => { dispatchedEvents.push(event.type); return true; },
    orkworks: {
      getTaskmasterSettings: async () => structuredClone(status),
      getAdviceRunStatus: async () => { runStatusCalls++; return { protocolVersion: 3, workspacePath, activeAttempt: null, latestOutcome: null }; },
      refreshTaskmasterModels: async (...args) => {
        modelRefresh++;
        refreshProviders.push(args[0]);
        const models = typeof pendingModels === "function" ? await pendingModels(...args) : pendingModels ? await pendingModels : ["live-model"];
        return models.map((item) => typeof item === "string" ? { id: item, displayName: item } : item);
      },
      getProviderModels: async () => { discovery++; return { models: ["discovered"] }; },
      saveTaskmasterSettings: async (value) => { saves.push(structuredClone(value)); return { ...structuredClone(status), settings: value, effectiveSettings: value }; },
      getInferenceTrust: async () => { inferenceTrustCalls++; return []; },
    },
  };
  t.after(() => { globalThis.window = previousWindow; });
  const values = [], dependencies = [], effects = [];
  let stateIndex = 0, effectIndex = 0;
  const hooks = {
    ...React,
    useRef(initial) { return hooks.useState({ current: initial })[0]; },
    useState(initial) {
      const index = stateIndex++;
      if (!(index in values)) values[index] = initial;
      return [values[index], (next) => { values[index] = typeof next === "function" ? next(values[index]) : next; }];
    },
    useEffect(callback, deps) {
      const index = effectIndex++;
      if (!dependencies[index] || deps.some((value, i) => !Object.is(value, dependencies[index][i]))) effects.push(callback);
      dependencies[index] = deps;
    },
  };
  const module = { exports: {} };
  new Function("require", "module", "exports", compiled.outputFiles[0].text)(
    (id) => id === "react" ? hooks : require(id),
    module,
    module.exports,
  );
  const render = () => { stateIndex = 0; effectIndex = 0; return module.exports.default({ enabledToolIds }); };
  const settle = async () => { while (effects.length) effects.shift()(); await new Promise(setImmediate); };
  render(); await settle();
  return {
    render,
    settle,
    saves,
    dispatchedEvents,
    discovery: () => discovery,
    modelRefresh: () => modelRefresh,
    refreshProviders: () => refreshProviders,
    runStatusCalls: () => runStatusCalls,
    inferenceTrustCalls: () => inferenceTrustCalls,
  };
}

function nodes(tree) {
  if (Array.isArray(tree)) return tree.flatMap(nodes);
  if (!tree || typeof tree !== "object") return [];
  if (typeof tree.type === "function") return nodes(tree.type(tree.props));
  return [tree, ...nodes(tree.props?.children)];
}
function text(tree) {
  if (Array.isArray(tree)) return tree.map(text).join("");
  if (tree && typeof tree === "object") return text(tree.props?.children);
  return tree == null || typeof tree === "boolean" ? "" : String(tree);
}

function checkboxByLabel(tree, name) {
  const label = nodes(tree).find(node => node.type === "label" && text(node).includes(name));
  const input = nodes(label).find(node => node.type === "input" && node.props.type === "checkbox");
  assert.ok(input, `Missing checkbox: ${name}`);
  return input;
}

test("recommendation settings show unsaved changes until the explicit Save", async (t) => {
  const view = await fixture(t, { provider: "codex", model: "saved-model" });
  const button = (label) => nodes(view.render()).find(node => node.type === "button" && text(node) === label);
  const save = () => button("Save recommendation settings");
  assert.match(button("Refresh model suggestions").props.className ?? "", /\bui-button--secondary\b/);
  assert.match(save().props.className ?? "", /\bui-button--secondary\b/);

  const checkbox = checkboxByLabel(view.render(), "Run Brain analysis");
  checkbox.props.onChange({ target: { checked: true } });
  assert.match(text(view.render()), /Unsaved recommendation changes/);
  assert.match(save().props.className ?? "", /\bui-button--primary\b/);
  assert.deepEqual(view.saves, []);
  save().props.onClick();
  await view.settle();
  assert.match(text(view.render()), /Recommendation settings saved/);
  assert.match(save().props.className ?? "", /\bui-button--secondary\b/);
  assert.doesNotMatch(text(view.render()), /Unsaved recommendation changes/);
  assert.equal(view.saves.length, 1);
});

test("knowledge updates save independently of Brain analysis without a configured provider", async (t) => {
  const view = await fixture(t, { provider: "", backgroundBrainAnalysis: false });
  const control = () => checkboxByLabel(view.render(), "Update shared knowledge automatically");
  assert.equal(control().props.checked, true);
  assert.match(text(view.render()), /GitHub Pages/);
  control().props.onChange({ target: { checked: false } });
  assert.match(text(view.render()), /Unsaved recommendation changes/);
  assert.deepEqual(view.saves, []);
  nodes(view.render()).find(node => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(control().props.checked, false);
  assert.equal(view.saves[0].automaticKnowledgeUpdates, false);
  assert.equal(view.saves[0].backgroundBrainAnalysis, false);
  assert.equal(view.saves[0].selection, null);
  assert.match(text(view.render()), /Recommendation settings saved/);
});

test("disabled knowledge updates survive opening settings and saving a Brain change", async (t) => {
  const view = await fixture(t, { automaticKnowledgeUpdates: false });
  const tree = view.render();
  assert.equal(checkboxByLabel(tree, "Update shared knowledge automatically").props.checked, false);
  checkboxByLabel(tree, "Run Brain analysis").props.onChange({ target: { checked: true } });
  nodes(view.render()).find(node => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves[0].automaticKnowledgeUpdates, false);
  assert.equal(view.saves[0].backgroundBrainAnalysis, true);
});

test("minimal Recommendations form shows Brain and knowledge controls, CLI providers, model, reasoning effort, and Save", async (t) => {
  const view = await fixture(t, { provider: "codex", supportsEffort: true });
  const tree = view.render();
  const rendered = text(tree);

  assert.match(rendered, /Recommendations/);
  assert.match(rendered, /Run Brain analysis automatically in the background/);
  assert.match(rendered, /Uses the selected coding CLI to inspect the workspace read-only\./);

  for (const removed of [
    /Settings scope/,
    /All workspaces/,
    /This workspace/,
    /Analysis context/,
    /Excluded paths/,
    /Minimum interval/,
    /Daily background AI evaluations/,
    /Background evaluations left today/,
    /Knowledge version/,
    /Analysis run/,
    /Custom inference executables/,
    /Ollama URL/,
  ]) {
    assert.doesNotMatch(rendered, removed);
  }
  assert.equal(nodes(tree).some((node) => node.type === "textarea"), false);
  assert.equal(nodes(tree).some((node) => node.props?.className?.includes("recommendation-facts")), false);
  assert.equal(view.runStatusCalls(), 0);
  assert.equal(view.inferenceTrustCalls(), 0);

  const checkbox = checkboxByLabel(tree, "Run Brain analysis");
  assert.equal(checkbox.props.checked, false);
  checkbox.props.onChange({ target: { checked: true } });
  view.render(); await view.settle();

  nodes(view.render()).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();

  assert.equal(view.saves.length, 1);
  assert.equal(view.saves[0].backgroundBrainAnalysis, true);
  assert.equal(view.saves[0].contextLevel, "workflow_context");
  assert.deepEqual(view.saves[0].excludedPaths, ["dist/**"]);
  assert.equal(view.saves[0].dailyEvaluationLimit, 8);
  assert.equal(view.saves[0].minIntervalMinutes, 60);
  assert.equal(view.saves[0].automaticKnowledgeUpdates, true);
  assert.deepEqual(view.saves[0].workspaceOverrides, { "/other": { enabled: false, contextLevel: "session_observations" } });
});

test("Provider select includes only Not configured, Codex, and Claude Code (excluding Ollama and custom adapters)", async (t) => {
  const view = await fixture(t, { provider: "" });
  const tree = view.render();
  const providerSelect = nodes(tree).find((node) => node.type === "select" && node.props["aria-label"] === "Provider");
  assert.ok(providerSelect);
  const options = nodes(providerSelect).filter((node) => node.type === "option");
  assert.deepEqual(options.map((o) => o.props.value), ["", "codex", "claude-code"]);
  assert.equal(text(options[0]), "Not configured");
  assert.equal(options.some((o) => o.props.value === "ollama" || o.props.value === "custom"), false);
});

test("no enabled coding tools leaves only Not configured and explains how to enable a provider", async (t) => {
  const view = await fixture(t, { provider: "", enabledToolIds: [] });
  const tree = view.render();
  const picker = nodes(tree).find(node => node.props["aria-label"] === "Provider");
  assert.deepEqual(nodes(picker).filter(node => node.type === "option").map(text), ["Not configured"]);
  assert.match(text(tree), /Enable Codex or Claude Code in Coding tools/);
});

test("only enabled Brain coding tools appear as provider choices", async (t) => {
  for (const id of ["codex", "claude-code"]) {
    const view = await fixture(t, { provider: "", enabledToolIds: [id, "custom", "generic-shell"] });
    const picker = nodes(view.render()).find(node => node.props["aria-label"] === "Provider");
    assert.deepEqual(nodes(picker).filter(node => node.type === "option").map(node => node.props.value), ["", id]);
    assert.equal(picker.props.value, "");
  }
});

test("a disabled saved tool stays clearable without loading or editing its models", async (t) => {
  const view = await fixture(t, { provider: "codex", enabledToolIds: ["claude-code"] });
  const tree = view.render();
  await view.settle();
  assert.equal(view.modelRefresh(), 0);
  assert.equal(nodes(tree).some(node => node.props["aria-label"] === "Model"), false);
  const picker = nodes(tree).find(node => node.props["aria-label"] === "Provider");
  assert.equal(picker.props.value, "codex");
  const saved = nodes(picker).find(node => node.type === "option" && node.props.value === "codex");
  assert.equal(saved.props.disabled, true);
  assert.match(text(saved), /disabled in Coding tools/);
  picker.props.onChange({ target: { value: "" } });
  assert.doesNotMatch(text(view.render()), /disabled in Coding tools/);
  assert.equal(view.saves.length, 0);
  nodes(view.render()).find(node => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves[0].selection, null);
});

test("unsupported saved providers (Ollama or custom) show an informational disabled option without model controls and let the user switch cleanly", async (t) => {
  for (const unsupported of ["ollama", "custom"]) {
    const view = await fixture(t, { provider: unsupported });
    const tree = view.render();
    assert.equal(view.modelRefresh(), 0);
    assert.equal(view.discovery(), 0);
    assert.doesNotMatch(text(tree), /Ollama URL/);
    assert.equal(nodes(tree).some((node) => node.type === "select" && node.props["aria-label"] === "Model"), false);
    assert.equal(nodes(tree).some((node) => node.type === "input" && node.props.list), false);

    const providerSelect = nodes(tree).find((node) => node.type === "select" && node.props["aria-label"] === "Provider");
    assert.equal(providerSelect.props.value, unsupported);
    const savedOption = nodes(providerSelect).find((node) => node.type === "option" && node.props.value === unsupported);
    assert.ok(savedOption);
    assert.equal(savedOption.props.disabled, true);
    assert.match(text(savedOption), new RegExp(`${unsupported} — unsupported for Brain analysis \\(choose Codex or Claude Code\\)`));

    providerSelect.props.onChange({ target: { value: "codex" } });
    view.render(); await view.settle();
    const afterTree = view.render();
    assert.ok(nodes(afterTree).some((node) => node.type === "select" && node.props["aria-label"] === "Model"));
    assert.deepEqual(view.refreshProviders(), ["codex"]);
  }
});

test("Codex loads suggestions automatically and allows explicit refresh", async (t) => {
  const view = await fixture(t, { provider: "codex" });
  view.render(); await view.settle();
  assert.equal(view.modelRefresh(), 1, "opening Settings loads models for Codex");
  assert.deepEqual(view.refreshProviders(), ["codex"]);
  view.render(); await view.settle();
  const button = nodes(view.render()).find((node) => node.type === "button" && text(node).includes("Refresh model suggestions"));
  assert.ok(button, "codex refresh action");
  button.props.onClick();
  await view.settle();
  const tree = view.render();
  assert.equal(view.modelRefresh(), 2);
  assert.match(text(tree), /Showing 1 live model suggestions/);
  assert.ok(nodes(tree).some((node) => node.type === "option" && node.props.value === "live-model"));
  assert.ok(nodes(tree).some((node) => node.type === "input" && node.props.list && node.props.value === " vendor/opaque model "));
});

test("Claude Code keeps static suggestions without live refresh", async (t) => {
  const view = await fixture(t, { provider: "claude-code" });
  assert.equal(view.modelRefresh(), 0);
  assert.doesNotMatch(text(view.render()), /Refresh model suggestions/);
  assert.ok(nodes(view.render()).some((node) => node.type === "option" && node.props.value === "static-model"));
});

test("a model refresh result is discarded after the selected provider changes", async (t) => {
  let resolveModels;
  const pendingModels = new Promise((resolve) => { resolveModels = resolve; });
  const view = await fixture(t, { provider: "codex", pendingModels: (provider) => provider === "codex" ? pendingModels : [] });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "select" && node.props.value === "codex").props.onChange({ target: { value: "claude-code" } });
  view.render(); await view.settle();
  resolveModels(["stale-codex-model"]);
  await new Promise(setImmediate);
  const tree = view.render();
  assert.doesNotMatch(text(tree), /stale-codex-model/);
  assert.doesNotMatch(text(tree), /Showing 1 live model suggestions/);
});

test("an unavailable saved CLI selection survives display and save unchanged", async (t) => {
  const view = await fixture(t, { missing: true, provider: "codex" });
  const tree = view.render();
  assert.match(text(tree), /codex — unavailable \(saved selection\)/);
  assert.equal(nodes(tree).find((node) => node.type === "select" && node.props.value === "codex")?.props.value, "codex");
  nodes(tree).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves.length, 1);
  assert.deepEqual(view.saves[0].selection, { provider: "codex", model: " vendor/opaque model ", reasoningEffort: undefined });
  assert.equal(view.discovery(), 0);
});

test("reasoning effort is disabled when provider does not support it and enabled when supported", async (t) => {
  const claudeView = await fixture(t, { provider: "claude-code" });
  const claudeEffort = nodes(claudeView.render()).find((node) => node.type === "select" && node.props["aria-label"] === "Reasoning effort");
  assert.ok(claudeEffort);
  assert.equal(claudeEffort.props.disabled, true);

  const codexView = await fixture(t, { provider: "codex", supportsEffort: true });
  const codexEffort = nodes(codexView.render()).find((node) => node.type === "select" && node.props["aria-label"] === "Reasoning effort");
  assert.ok(codexEffort);
  assert.equal(codexEffort.props.disabled, false);
  assert.deepEqual(nodes(codexEffort).filter((n) => n.type === "option").map((o) => text(o)), ["Provider default", "Low", "Medium", "High"]);
  codexEffort.props.onChange({ target: { value: "high" } });
  codexView.render(); await codexView.settle();
  nodes(codexView.render()).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await codexView.settle();
  assert.equal(codexView.saves[0].selection.reasoningEffort, "high");
});

test("unsupported stored effort is rejected instead of silently dropped or saved", async (t) => {
  const view = await fixture(t, { provider: "claude-code", effort: "high" });
  const tree = view.render();
  nodes(tree).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves.length, 0);
  assert.match(text(view.render()), /does not support reasoning effort/);
});

test("static models appear in a visible picker and a blank model gets a draft default", async (t) => {
  const view = await fixture(t, { provider: "claude-code", model: "" });
  view.render(); await view.settle();
  const tree = view.render();
  const picker = nodes(tree).find((node) => node.type === "select" && node.props["aria-label"] === "Model");
  assert.ok(picker, "models must be visible in a dropdown");
  assert.equal(picker.props.value, "static-model");
  assert.equal(view.saves.length, 0, "default is draft-only");
});

test("automatic discovery defaults a blank model but preserves edits during loading", async (t) => {
  for (const edited of [null, "my-model", ""]) {
    let resolveModels;
    const view = await fixture(t, { provider: "codex", model: "", pendingModels: new Promise((resolve) => { resolveModels = resolve; }) });
    view.render(); await view.settle();
    if (edited !== null) nodes(view.render()).find((node) => node.type === "input" && node.props.list).props.onChange({ target: { value: edited } });
    resolveModels(["first-live", "second-live"]);
    await view.settle(); view.render(); await view.settle();
    const input = nodes(view.render()).find((node) => node.type === "input" && node.props.list);
    assert.equal(input.props.value, edited ?? "first-live");
    assert.equal(view.saves.length, 0);
  }
});

test("switching providers uses that provider's default and picking a model updates the draft", async (t) => {
  const view = await fixture(t, { provider: "codex" });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "select" && node.props.value === "codex").props.onChange({ target: { value: "claude-code" } });
  view.render(); await view.settle();
  const picker = nodes(view.render()).find((node) => node.type === "select" && node.props["aria-label"] === "Model");
  assert.equal(picker.props.value, "static-model");
  picker.props.onChange({ target: { value: "" } });
  view.render(); await view.settle();
  assert.equal(nodes(view.render()).find((node) => node.type === "input" && node.props.list).props.value, "");
});

test("failed automatic discovery keeps the saved model usable and refresh can retry", async (t) => {
  let fail = true;
  const view = await fixture(t, { provider: "codex", pendingModels: async () => {
    if (fail) throw new Error("offline");
    return ["recovered-model"];
  } });
  view.render(); await view.settle();
  assert.match(text(view.render()), /offline/);
  assert.equal(nodes(view.render()).find((node) => node.type === "input" && node.props.list).props.value, " vendor/opaque model ");
  fail = false;
  nodes(view.render()).find((node) => node.type === "button" && text(node).includes("Refresh model suggestions")).props.onClick();
  await view.settle();
  assert.doesNotMatch(text(view.render()), /offline/);
  assert.ok(nodes(view.render()).some((node) => node.type === "option" && node.props.value === "recovered-model"));
});

test("discovered display names show the canonical ID and save only the selected ID", async (t) => {
  const view = await fixture(t, { provider: "codex", pendingModels: Promise.resolve([{ id: "gpt-6.1-sol", displayName: "GPT-6.1-Sol" }]) });
  view.render(); await view.settle();
  const tree = view.render();
  const picker = nodes(tree).find((node) => node.type === "select" && node.props["aria-label"] === "Model");
  const option = nodes(picker).find((node) => node.type === "option" && node.props.value === "gpt-6.1-sol");
  assert.ok(option, "the option value must be the canonical model ID");
  assert.match(text(option), /GPT-6\.1-Sol.*gpt-6\.1-sol/);
  picker.props.onChange({ target: { value: option.props.value } });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves[0].selection.model, "gpt-6.1-sol");
  assert.equal(view.discovery(), 0, "Taskmaster must not refresh Peon models");
  assert.match(text(view.render()), /does not confirm successful execution/);
});

test("a manually entered display name stays literal and is identified as unverified", async (t) => {
  const view = await fixture(t, { provider: "codex", model: "gpt-6.1-sol", pendingModels: Promise.resolve([{ id: "gpt-6.1-sol", displayName: "GPT-6.1-Sol" }]) });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "input" && node.props.list).props.onChange({ target: { value: "GPT-6.1-Sol" } });
  view.render(); await view.settle();
  const tree = view.render();
  assert.match(text(tree), /Custom model ID.*unverified/);
  assert.equal(nodes(tree).find((node) => node.type === "input" && node.props.list).props.value, "GPT-6.1-Sol");
  nodes(view.render()).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves[0].selection.model, "GPT-6.1-Sol");
});

test("saving recommendation settings dispatches orkworks:taskmaster-settings-saved on window", async (t) => {
  const view = await fixture(t, { provider: "codex", model: "gpt-5.4" });
  view.render(); await view.settle();
  assert.deepEqual(view.dispatchedEvents, []);

  nodes(view.render()).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();

  assert.equal(view.saves.length, 1);
  assert.deepEqual(view.dispatchedEvents, ["orkworks:taskmaster-settings-saved"]);
});
