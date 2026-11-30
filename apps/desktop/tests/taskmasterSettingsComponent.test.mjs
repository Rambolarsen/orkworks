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
  external: ["./InferenceTrustSettings"],
});
const compiled = await compile("TaskmasterSettings");
const compiledTrust = await compile("InferenceTrustSettings");

// Drive this component's state/effect boundary without replacing its render,
// selection, save, or discovery logic. IPC is the external dependency.
async function fixture(t, { state = "execution_inactive", missing = false, effort, trust = false, provider = "custom", workspacePath = null, knowledgeError = null, runStatus = { workspacePath: "/workspace", activeAttempt: null, latestOutcome: null }, pendingModels = null, model = " vendor/opaque model " } = {}) {
  const settings = { enabled: true, selection: { provider, model, reasoningEffort: effort }, contextLevel: "workflow_context", excludedPaths: [], dailyEvaluationLimit: 8, minIntervalMinutes: 60, automaticKnowledgeUpdates: true, workspaceOverrides: {} };
  const providers = ["custom", "codex", "ollama", "claude-code"].map((id) => ({ id, label: id, state: id === "custom" ? state : "ready", models: ["codex", "ollama"].includes(id) ? [] : ["static-model"], supportsReasoningEffort: false }));
  let status = { settings, effectiveSettings: settings, providers: missing ? [] : providers, remainingEvaluations: 8, analysisStatus: state, knowledgeVersion: null, lastEvaluatedAt: null, workspacePath, knowledgeUpdate: { version: null, lastSuccessfulUpdate: null, lastError: knowledgeError } };
  let discovery = 0, modelRefresh = 0;
  let currentRunStatus = runStatus;
  let activeWorkspacePath = workspacePath;
  const intervalCallbacks = [];
  const saves = [];
  let approved = false;
  const previousWindow = globalThis.window;
  globalThis.window = { setInterval: (callback) => { intervalCallbacks.push(callback); return intervalCallbacks.length; }, clearInterval: () => {}, addEventListener: () => {}, removeEventListener: () => {}, orkworks: {
    getTaskmasterSettings: async () => structuredClone(status),
    getAdviceRunStatus: async (workspace) => {
      assert.equal(typeof workspace, "string");
      assert.ok(workspace.length > 0);
      return { protocolVersion: 3, ...structuredClone(currentRunStatus) };
    },
    refreshTaskmasterModels: async (...args) => { modelRefresh++; const models = typeof pendingModels === "function" ? await pendingModels(...args) : pendingModels ? await pendingModels : ["live-model"]; return models.map((model) => typeof model === "string" ? { id: model, displayName: model } : model); },
    getProviderModels: async () => { discovery++; return { models: ["discovered"] }; },
    saveTaskmasterSettings: async (value) => { saves.push(structuredClone(value)); return { ...structuredClone(status), settings: value, effectiveSettings: value }; },
    getInferenceTrust: async () => [{ id: "custom", name: "Custom", state: approved ? "approved" : "approval_required", resolvedPath: "/tools/custom", revision: { documentRevision: "a".repeat(64), generation: "0", digest: "b".repeat(64) }, definition: { command: "custom", args: [], input: "stdin", timeoutSecs: 60 } }],
    approveInferenceAdapter: async (request) => { saves.push(request); approved = true; return true; },
  } };
  t.after(() => { globalThis.window = previousWindow; });
  const values = [], dependencies = [], effects = [];
  let stateIndex = 0, effectIndex = 0;
  const hooks = { ...React,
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
  new Function("require", "module", "exports", (trust ? compiledTrust : compiled).outputFiles[0].text)(
    (id) => id === "react" ? hooks : id === "./InferenceTrustSettings" ? { default: () => null } : require(id), module, module.exports,
  );
  const render = () => { stateIndex = 0; effectIndex = 0; return module.exports.default({ currentWorkspacePath: activeWorkspacePath }); };
  const settle = async () => { while (effects.length) effects.shift()(); await new Promise(setImmediate); };
  render(); await settle();
  return { render, settle, saves, discovery: () => discovery, modelRefresh: () => modelRefresh, setRunStatus: (value) => { currentRunStatus = value; }, setWorkspace: (path) => { status = { ...status, workspacePath: path }; activeWorkspacePath = path; }, tick: () => intervalCallbacks.at(-1)?.() };
}

function nodes(tree) {
  if (Array.isArray(tree)) return tree.flatMap(nodes);
  if (!tree || typeof tree !== "object") return [];
  return [tree, ...nodes(tree.props?.children)];
}
function text(tree) {
  if (Array.isArray(tree)) return tree.map(text).join("");
  if (tree && typeof tree === "object") return text(tree.props?.children);
  return tree == null || typeof tree === "boolean" ? "" : String(tree);
}

test("Taskmaster renders inactive custom state without requesting model discovery", async (t) => {
  const view = await fixture(t);
  const tree = view.render(); await view.settle();
  assert.match(text(tree), /Custom background execution is not active/);
  assert.equal(view.discovery(), 0);
  assert.equal(nodes(tree).find((node) => node.type === "input" && node.props.list)?.props.value, " vendor/opaque model ");
});

test("Codex and Ollama load suggestions automatically and allow explicit refresh", async (t) => {
  for (const provider of ["codex", "ollama"]) {
    const view = await fixture(t, { provider });
    view.render(); await view.settle();
    assert.equal(view.modelRefresh(), 1, "opening Settings loads models for the selected provider");
    view.render(); await view.settle();
    const button = nodes(view.render()).find((node) => node.type === "button" && text(node).includes("Refresh model suggestions"));
    assert.ok(button, `${provider} refresh action`);
    button.props.onClick();
    await view.settle();
    const tree = view.render();
    assert.equal(view.modelRefresh(), 2);
    assert.match(text(tree), /Showing 1 live model suggestions/);
    assert.ok(nodes(tree).some((node) => node.type === "option" && node.props.value === "live-model"));
    assert.ok(nodes(tree).some((node) => node.type === "input" && node.props.list && node.props.value === " vendor/opaque model "));
  }
});

test("Claude Code and custom providers keep static suggestions without live refresh", async (t) => {
  for (const provider of ["claude-code", "custom"]) {
    const view = await fixture(t, { provider });
    assert.equal(view.modelRefresh(), 0);
    assert.doesNotMatch(text(view.render()), /Refresh model suggestions/);
    assert.ok(nodes(view.render()).some((node) => node.type === "option" && node.props.value === "static-model"));
  }
});

test("a model refresh result is discarded after the selected provider changes", async (t) => {
  let resolveModels;
  const pendingModels = new Promise((resolve) => { resolveModels = resolve; });
  const view = await fixture(t, { provider: "codex", pendingModels: (provider) => provider === "codex" ? pendingModels : [] });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "select" && node.props.value === "codex").props.onChange({ target: { value: "ollama" } });
  view.render(); await view.settle();
  resolveModels(["stale-codex-model"]);
  await new Promise(setImmediate);
  const tree = view.render();
  assert.doesNotMatch(text(tree), /stale-codex-model/);
  assert.doesNotMatch(text(tree), /Showing 1 live model suggestions/);
});

test("analysis failure detail is shown separately from provider readiness and knowledge errors", async (t) => {
  const view = await fixture(t, {
    workspacePath: "/workspace",
    knowledgeError: "knowledge signature check failed",
    runStatus: { workspacePath: "/workspace", activeAttempt: null, latestOutcome: { state: "failed", startedAt: "start", completedAt: "finish", trigger: "background", provider: "codex", model: "gpt-x", errorSummary: "context collection failed" } },
  });
  view.render(); await view.settle();
  const rendered = text(view.render());
  assert.match(rendered, /Failed background analysis · codex \/ gpt-x: context collection failed/);
  assert.match(rendered, /Knowledge update: knowledge signature check failed/);
  assert.match(rendered, /Check the failure details first\. If they report a model or request validation failure/);
  assert.match(rendered, /A failure alone does not identify which setting caused it/);
  assert.doesNotMatch(rendered, /legacy global error/);
});

test("analysis status polling follows the selected workspace while Settings remains open", async (t) => {
  const view = await fixture(t, {
    workspacePath: "/workspace-one",
    runStatus: { workspacePath: "/workspace-one", activeAttempt: null, latestOutcome: null },
  });
  view.render(); await view.settle();
  view.setRunStatus({ workspacePath: "/workspace-one", activeAttempt: null, latestOutcome: { state: "failed", startedAt: "start", completedAt: "finish", trigger: "manual", provider: "codex", model: "old-model", errorSummary: "old workspace failure" } });
  view.tick(); await view.settle();
  assert.match(text(view.render()), /old workspace failure/);
  view.setWorkspace("/workspace-two");
  assert.doesNotMatch(text(view.render()), /old workspace failure/);
  view.setRunStatus({ workspacePath: "/workspace-two", activeAttempt: null, latestOutcome: { state: "failed", startedAt: "start", completedAt: "finish", trigger: "manual", provider: "ollama", model: "llama3", errorSummary: "provider failed" } });
  view.tick(); await view.settle();
  assert.match(text(view.render()), /Failed manual analysis · ollama \/ llama3: provider failed/);
});

test("an unavailable saved selection survives display and save unchanged", async (t) => {
  const view = await fixture(t, { missing: true });
  const tree = view.render();
  assert.match(text(tree), /custom — unavailable \(saved selection\)/);
  assert.equal(nodes(tree).find((node) => node.type === "select" && node.props.value === "custom")?.props.value, "custom");
  nodes(tree).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves.length, 1);
  assert.deepEqual(view.saves[0].selection, { provider: "custom", model: " vendor/opaque model ", reasoningEffort: undefined });
  assert.equal(view.discovery(), 0);
});

test("unsupported stored effort is rejected instead of silently dropped or saved", async (t) => {
  const view = await fixture(t, { effort: "high" });
  const tree = view.render();
  nodes(tree).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves.length, 0);
  assert.match(text(view.render()), /does not support reasoning effort/);
});

test("executable approval displays conditional execution eligibility, not inactive execution", async (t) => {
  const view = await fixture(t, { trust: true });
  assert.doesNotMatch(text(view.render()), /does not enable execution|execution inactive|remains inactive/i);
  nodes(view.render()).find((node) => node.type === "button" && text(node) === "Review and approve executable").props.onClick();
  await view.settle();
  assert.equal(view.saves.length, 1);
  assert.equal(view.saves[0].harnessId, "custom");
  const rendered = text(view.render());
  assert.match(rendered, /Approved/);
  assert.match(rendered, /selected.*background analysis/i);
  assert.doesNotMatch(rendered, /does not enable execution|execution inactive|remains inactive/i);
});


test("Taskmaster explains the verified knowledge prerequisite while preserving provider configuration", async (t) => {
  const view = await fixture(t, { state: "knowledge_unavailable", provider: "codex" });
  const tree = view.render(); await view.settle();
  assert.match(text(tree), /Verified reference knowledge required/);
  assert.ok(nodes(tree).some((node) => node.type === "input" && node.props.list));
  assert.equal(view.modelRefresh(), 1);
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


test("Ollama discovery follows the draft URL and ignores a previous URL's result", async (t) => {
  let resolveOld;
  const urls = [];
  const old = new Promise((resolve) => { resolveOld = resolve; });
  const view = await fixture(t, { provider: "ollama", model: "", pendingModels: async (provider, url) => {
    assert.equal(provider, "ollama"); urls.push(url);
    return url === "http://127.0.0.1:11434" ? old : ["draft-url-model"];
  } });
  view.render(); await view.settle();
  nodes(view.render()).find((node) => node.type === "input" && node.props.value === "http://127.0.0.1:11434").props.onChange({ target: { value: "http://127.0.0.1:22434" } });
  view.render(); await view.settle(); view.render(); await view.settle();
  resolveOld(["stale-url-model"]); await view.settle();
  assert.deepEqual(urls, ["http://127.0.0.1:11434", "http://127.0.0.1:22434"]);
  assert.equal(nodes(view.render()).find((node) => node.type === "input" && node.props.list).props.value, "draft-url-model");
  assert.doesNotMatch(text(view.render()), /stale-url-model/);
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
  nodes(tree).find((node) => node.type === "button" && text(node) === "Save recommendation settings").props.onClick();
  await view.settle();
  assert.equal(view.saves[0].selection.model, "GPT-6.1-Sol");
});
