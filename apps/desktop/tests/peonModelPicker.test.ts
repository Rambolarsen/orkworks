import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { pushProviderSettings } from "../electron/providerSettingsSync.ts";
import type { ProviderSettings } from "../src/providerTypes.ts";

function baseSettings(peonModel: ProviderSettings["peonModel"]): ProviderSettings {
  return {
    version: 1,
    revision: 1,
    peonModel,
    ollamaBaseUrl: "http://127.0.0.1:11434",
    providers: [
      { id: "copilot", model: null, enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
      { id: "ollama", model: null, enabled: true, fallbackOrder: 1, defaultState: "unknown", overrideState: null },
    ],
  };
}

const okResponse = () =>
  new Response(JSON.stringify({ appliedRevision: 1, appliedAt: "now", lastApplyError: null }));

test("pushProviderSettings sends peonModel:null to the sidecar", async () => {
  const bodies: Record<string, unknown>[] = [];
  const fetchImpl = async (_url: string, init?: RequestInit) => {
    bodies.push(JSON.parse(String(init?.body)));
    return okResponse();
  };
  await pushProviderSettings("http://127.0.0.1:4444", baseSettings(null), fetchImpl);
  assert.equal(bodies[0]?.peonModel, null);
});

test("pushProviderSettings sends peonModel string to the sidecar", async () => {
  const bodies: Record<string, unknown>[] = [];
  const fetchImpl = async (_url: string, init?: RequestInit) => {
    bodies.push(JSON.parse(String(init?.body)));
    return okResponse();
  };
  await pushProviderSettings("http://127.0.0.1:4444", baseSettings("deepseek-v4-pro"), fetchImpl);
  assert.equal(bodies[0]?.peonModel, "deepseek-v4-pro");
});

test("pushProviderSettings serializes provider override and clearing distinctly", async () => {
  const bodies: Record<string, any>[] = [];
  const fetchImpl = async (_url: string, init?: RequestInit) => {
    bodies.push(JSON.parse(String(init?.body)));
    return okResponse();
  };
  const settings = baseSettings("global-model");
  settings.providers[1]!.model = "llama3";

  await pushProviderSettings("http://127.0.0.1:4444", settings, fetchImpl);
  settings.providers[1]!.model = null;
  await pushProviderSettings("http://127.0.0.1:4444", settings, fetchImpl);

  assert.equal(bodies[0]?.providers?.find((entry: any) => entry.id === "ollama")?.model, "llama3");
  assert.equal(bodies[1]?.providers?.find((entry: any) => entry.id === "ollama")?.model, null);
  assert.equal(bodies[0]?.peonModel, "global-model");
  assert.equal(bodies[1]?.peonModel, "global-model");
});

test("SettingsModal has a peon model selector", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /Peon model/);
  assert.match(source, /provider-model-select/);
  assert.match(source, /testAndApplyPeonProvider/);
});

test("SettingsModal applies before saving model changes", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /testAndApplyPeonProvider/);
  assert.match(source, /savePeonSelection/);
  assert.match(source, /peonApplyMatches/);
});

test("SettingsModal renders verify affordance and status region for Ollama", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /verifyPeonProvider/);
  assert.match(source, /role="status"/);
});

test("SettingsModal shows a spinner and elapsed time while verifying", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /provider-verify-spinner/);
  assert.match(source, /peonBusyElapsedSeconds/);
  // The elapsed-time hint wording lives in the pure presentation module.
  const presentation = readFileSync(new URL("../src/settingsPresentation.ts", import.meta.url), "utf8");
  assert.match(source, /verifyElapsedSuffix\(peonBusyElapsedSeconds\)/);
  assert.match(presentation, /can take up to a minute/);
});

test("SettingsModal uses one provider selection without fallbacks", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /Peon provider/);
  assert.match(source, /Enter model manually/);
  assert.match(source, /Apply/);
  assert.match(source, /Save/);
});
