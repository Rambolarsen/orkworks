import test from "node:test";
import assert from "node:assert/strict";

import {
  CUSTOM_MODEL_VALUE,
  activeNewSessionHarnesses,
  antigravityOrchestratorHint,
  canStartNewSession,
  detectedSelectableHarnesses,
  isAntigravityOrchestratorModel,
  modelOptionDisplayName,
  normalizeActiveHarnessIds,
  orderVisibleModels,
  resolveModelChoice,
  syncDraftWithHarnesses,
} from "../src/newSessionDialogState.ts";
import type { HarnessConfig } from "../src/harnessTypes.ts";

function harness(id: string, name = id, defaultModel = ""): HarnessConfig {
  return {
    id,
    name,
    retired: false,
    harness: "generic-shell",
    command: id,
    args: [],
    defaultModel,
    capabilities: {
      nativeVoice: false,
      requiresMicrophonePermission: false,
      orkworksDictation: false,
      orkworksVoiceCommands: false,
    },
    isBuiltin: true,
  };
}

test("syncDraftWithHarnesses replaces a saved retired Gemini selection", () => {
  const draft = syncDraftWithHarnesses(
    { harnessId: "", model: "" },
    [
      { ...harness("gemini", "Gemini CLI"), retired: true },
      harness("antigravity", "Antigravity CLI"),
    ],
    { harnessId: "gemini", model: "gemini-2.5-pro" },
  );

  assert.deepEqual(draft, { harnessId: "antigravity", model: "" });
  assert.equal(
    canStartNewSession(
      [{ ...harness("gemini"), retired: true }, harness("antigravity")],
      "gemini",
    ),
    false,
  );
});

test("retired Gemini current drafts clear their model and add Antigravity to active tools", () => {
  const harnesses = [
    { ...harness("gemini", "Gemini CLI"), retired: true },
    harness("antigravity", "Antigravity CLI"),
    harness("generic-shell", "Shell"),
  ];

  assert.deepEqual(
    syncDraftWithHarnesses({ harnessId: "gemini", model: "gemini-2.5-pro" }, harnesses),
    { harnessId: "antigravity", model: "" },
  );
  assert.deepEqual(
    activeNewSessionHarnesses(harnesses, ["gemini"]).map((entry) => entry.id),
    ["antigravity", "generic-shell"],
  );
  assert.deepEqual(normalizeActiveHarnessIds(harnesses, ["gemini"]), ["antigravity"]);
});

test("retiring a custom harness does not enable Antigravity", () => {
  const harnesses = [
    { ...harness("custom", "Custom"), retired: true },
    harness("antigravity", "Antigravity CLI"),
    harness("generic-shell", "Shell"),
  ];

  assert.deepEqual(
    activeNewSessionHarnesses(harnesses, ["custom"]).map((entry) => entry.id),
    ["generic-shell"],
  );
  assert.deepEqual(normalizeActiveHarnessIds(harnesses, ["custom"]), []);
});

test("syncDraftWithHarnesses hydrates an empty draft when harnesses arrive later", () => {
  const draft = syncDraftWithHarnesses(
    { harnessId: "", model: "" },
    [harness("codex", "Codex", "gpt-5-codex")],
  );

  assert.equal(draft.harnessId, "codex");
  assert.equal(draft.model, "gpt-5-codex");
});

test("syncDraftWithHarnesses prefers saved draft when harnesses arrive later", () => {
  const draft = syncDraftWithHarnesses(
    { harnessId: "", model: "" },
    [harness("codex", "Codex", "gpt-5-codex"), harness("gemini", "Gemini CLI", "gemini-2.5-pro")],
    { harnessId: "gemini", model: "gemini-2.5-flash" },
  );

  assert.deepEqual(draft, { harnessId: "gemini", model: "gemini-2.5-flash" });
});

test("syncDraftWithHarnesses keeps an existing valid selection", () => {
  const draft = syncDraftWithHarnesses(
    { harnessId: "gemini", model: "gemini-2.5-pro" },
    [harness("codex", "Codex"), harness("gemini", "Gemini CLI", "gemini-2.5-flash")],
  );

  assert.deepEqual(draft, { harnessId: "gemini", model: "gemini-2.5-pro" });
});

test("canStartNewSession allows the empty-harness fallback when harnesses are unavailable", () => {
  assert.equal(canStartNewSession([], ""), true);
  assert.equal(canStartNewSession([harness("codex")], ""), false);
  assert.equal(canStartNewSession([harness("codex")], "codex"), true);
});

test("detectedSelectableHarnesses keeps Shell and filters unavailable coding tools", () => {
  const harnesses = [harness("opencode", "OpenCode"), harness("generic-shell", "Shell")];

  assert.deepEqual(
    detectedSelectableHarnesses(harnesses, new Set(["generic-shell"])).map((entry) => entry.id),
    ["generic-shell"],
  );
  assert.equal(canStartNewSession(harnesses, "opencode", new Set(["generic-shell"])), false);
  assert.equal(canStartNewSession(harnesses, "generic-shell", new Set(["generic-shell"])), true);
});

test("canStartNewSession rejects a stale harness when detection filters every tool", () => {
  assert.equal(canStartNewSession([harness("opencode", "OpenCode")], "opencode", new Set()), false);
  assert.equal(canStartNewSession([harness("opencode", "OpenCode")], "", new Set()), true);
});

test("resolveModelChoice passes a listed model through the select", () => {
  const choice = resolveModelChoice(["opus", "sonnet"], "opus", false);
  assert.deepEqual(choice, { custom: false, selectValue: "opus", model: "opus" });
});

test("resolveModelChoice reveals the custom input and trims the typed id", () => {
  const choice = resolveModelChoice(["opus"], "  claude-opus-5-5 ", true);
  assert.deepEqual(choice, { custom: true, selectValue: CUSTOM_MODEL_VALUE, model: "claude-opus-5-5" });
});

test("resolveModelChoice falls back to the default model for a blank custom id", () => {
  const choice = resolveModelChoice(["opus"], "   ", true);
  assert.equal(choice.custom, true);
  assert.equal(choice.model, undefined);
});

test("resolveModelChoice drops an unlisted model unless custom entry is flagged", () => {
  assert.deepEqual(resolveModelChoice(["opus"], "claude-x", false), { custom: false, selectValue: "", model: undefined });
});

test("resolveModelChoice offers no custom entry without a model list", () => {
  assert.deepEqual(resolveModelChoice([], "claude-x", true), { custom: false, selectValue: "", model: undefined });
});

test("orderVisibleModels places Antigravity Orchestrator models first while preserving order", () => {
  const models = [
    "gemini-4-neon-high",
    "gemini-helium-high",
    "gemini-pro-orchestrator-neon",
    "gemini-pro-orchestrator",
    "claude-sonnet-5-5-high",
  ];
  assert.deepEqual(orderVisibleModels("antigravity", models), [
    "gemini-pro-orchestrator-neon",
    "gemini-pro-orchestrator",
    "gemini-4-neon-high",
    "gemini-helium-high",
    "claude-sonnet-5-5-high",
  ]);
  assert.deepEqual(orderVisibleModels("codex", models), models);
});

test("modelOptionDisplayName prefers non-empty displayName and falls back to model id", () => {
  const options = [
    { id: "gemini-pro-orchestrator-neon", displayName: "Orchestrator (Neon)", reasoningEfforts: [], defaultReasoningEffort: null },
    { id: "gemini-4-neon-high", displayName: "   ", reasoningEfforts: [], defaultReasoningEffort: null },
  ];
  assert.equal(modelOptionDisplayName("gemini-pro-orchestrator-neon", options), "Orchestrator (Neon)");
  assert.equal(modelOptionDisplayName("gemini-4-neon-high", options), "gemini-4-neon-high");
  assert.equal(modelOptionDisplayName("unknown-model", options), "unknown-model");
  assert.equal(modelOptionDisplayName("unknown-model", undefined), "unknown-model");
});

test("antigravityOrchestratorHint explains planner/executor pairing only for Antigravity Orchestrator models", () => {
  assert.equal(isAntigravityOrchestratorModel("gemini-pro-orchestrator"), true);
  assert.equal(isAntigravityOrchestratorModel("gemini-pro-orchestrator-neon"), true);
  assert.equal(isAntigravityOrchestratorModel("gemini-helium-high"), false);

  const hint = antigravityOrchestratorHint("antigravity", "gemini-pro-orchestrator-neon");
  assert.ok(hint);
  assert.match(hint, /planner/i);
  assert.match(hint, /executor/i);
  assert.match(hint, /\/model/);

  assert.equal(antigravityOrchestratorHint("antigravity", "gemini-helium-high"), null);
  assert.equal(antigravityOrchestratorHint("antigravity", ""), null);
  assert.equal(antigravityOrchestratorHint("codex", "gemini-pro-orchestrator-neon"), null);
});
