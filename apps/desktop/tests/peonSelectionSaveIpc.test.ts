import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { ModuleKind, ScriptTarget, transpileModule } from "typescript";
import { createPeonSelectionTransaction, normalizePeonSelectionInput } from "../electron/peonSelectionTransaction.ts";
import { DEFAULT_HOTKEYS, readSettings, settingsWithPeonSelection, writeSettings } from "../electron/settingsMemory.ts";
import type { PeonSelectionSaveResult } from "../src/providerTypes.ts";

const main = readFileSync(new URL("../electron/main.ts", import.meta.url), "utf8");
function snippet(startMarker: string, endMarker: string): string {
  const start = main.indexOf(startMarker);
  const end = main.indexOf(endMarker, start);
  assert.ok(start >= 0 && end > start, `missing main-process code: ${startMarker}`);
  return main.slice(start, end);
}

// Execute the registered production handler, projection and settings queue.
// The capture invalidation callback records the production fence's entry.
function saveHarness(directory: string, persist = writeSettings, revoke = async () => {},
  assertCurrent = () => {}, assertWritable = () => {}, invalidate = () => {},
  sync = async (providers: ReturnType<typeof readSettings>["providers"]) =>
    Response.json({ appliedRevision: providers.revision, appliedAt: "now", lastApplyError: null })) {
  const selection = { provider: "copilot", model: "gpt-5", reasoningEffort: "high" };
  const applied = { ...selection, ollamaBaseUrl: null, appliedAt: "now", connectionRevision: 1 };
  const transaction = createPeonSelectionTransaction({
    verify: async ({ provider, generation }) => ({
      ok: true, provider, generation, models: ["gpt-5"], ollamaBaseUrl: null,
      capabilities: { connectivity: true, modelDiscovery: true, providerDefault: true, testInference: true },
    }),
    discover: async () => ["gpt-5"],
    apply: async () => applied,
    getApplied: async () => applied,
  });
  let handler!: (_event: unknown, value: unknown) => Promise<PeonSelectionSaveResult>;
  const injected = {
    ipcMain: { handle: (_channel: string, callback: typeof handler) => { handler = callback; } },
    app: { getPath: () => directory },
    DEFAULT_HOTKEYS, normalizePeonSelectionInput, readSettings, settingsWithPeonSelection,
    writeSettings: persist, peonTransaction: transaction,
    assertPeonSettingsRestored: assertWritable,
    settingsOwner: { read: () => readSettings(directory), write: (settings: Parameters<typeof writeSettings>[1]) => persist(directory, settings), assertWritable },
    revokePeonBeforePreferenceChange: revoke,
    invalidatePeonCapture: invalidate,
    sidecarSend: async (port: number, route: string, options: { method: string; jsonBody: ReturnType<typeof readSettings>["providers"]; signal: AbortSignal }) => {
      assert.equal(port, 1234);
      assert.equal(route, "settings/providers");
      assert.equal(options.method, "POST");
      assert.ok(options.signal instanceof AbortSignal);
      return sync(options.jsonBody);
    },
    runtime: {
      runReady: (operation: (context: { port: number; signal: AbortSignal; assertCurrent(): void }) => Promise<unknown>) =>
        operation({ port: 1234, signal: new AbortController().signal, assertCurrent }),
    },
    persistedOllamaBaseUrl: () => "http://127.0.0.1:11434",
  };
  const compiled = transpileModule(`
    let currentSettings = readSettings(app.getPath("userData"));
    let settingsWriteQueue = Promise.resolve();
    ${snippet("function rendererSettings(", "function providerModelCacheKey(")}
    const projectSettings = settings => rendererSettings(settings);
    ${snippet("  let peonAuthorityChanges = 0;", "  const compareClaude = claudeDiagnosticsEnabled(")}
    ${snippet('  ipcMain.handle("save-peon-selection"', "  // Compatibility IPC")}
  `, { compilerOptions: { module: ModuleKind.CommonJS, target: ScriptTarget.ES2022 } }).outputText;
  new Function(...Object.keys(injected), compiled)(...Object.values(injected));
  return { transaction, selection, save: (value: unknown = selection) => handler(undefined, value) };
}

test("Peon save IPC projects persisted settings and default hotkeys after Apply", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const { transaction, selection, save } = saveHarness(directory);
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    const result = await save();
    assert.equal(result.ok, true);
    if (!result.ok) return;
    assert.deepEqual(result.settings.providers.peonSelection, selection);
    assert.equal(result.settings.providers.revision, 1);
    assert.equal(result.settings.defaultHotkeys.newSession, "CmdOrCtrl+N");
    assert.deepEqual(result.settings, { ...readSettings(directory), defaultHotkeys: DEFAULT_HOTKEYS });
    assert.equal(Object.hasOwn(result, "providerApplyStatus"), false);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon Save synchronizes the persisted changed selection to the running sidecar before success", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const before = settingsWithPeonSelection(readSettings(directory), { provider: "copilot", model: "gpt-5", reasoningEffort: "low" });
    writeSettings(directory, before);
    let sidecarSettings = before.providers;
    const { transaction, selection, save } = saveHarness(directory, writeSettings, undefined, undefined, undefined, undefined, async providers => {
      assert.deepEqual(readSettings(directory).providers, providers);
      sidecarSettings = providers;
      return Response.json({ appliedRevision: providers.revision, appliedAt: "now", lastApplyError: null });
    });
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    assert.equal((await save()).ok, true);
    assert.deepEqual(sidecarSettings.peonSelection, selection);
    assert.deepEqual(sidecarSettings, readSettings(directory).providers);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon Save reports a failed sidecar sync and can retry the persisted selection", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const failures = [
      { response: () => Response.json({ appliedRevision: null, appliedAt: null, lastApplyError: "settings rejected" }), expected: /saved locally.*settings rejected/i },
      { response: () => new Response(null, { status: 503 }), expected: /saved locally.*503/i },
      { response: () => Response.json({ appliedRevision: 0, appliedAt: null, lastApplyError: null }), expected: /saved locally.*did not confirm/i },
    ];
    const { transaction, selection, save } = saveHarness(directory, writeSettings, undefined, undefined, undefined, undefined, async providers =>
      failures.shift()?.response() ?? Response.json({ appliedRevision: providers.revision, appliedAt: "now", lastApplyError: null }));
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    for (const { expected } of [...failures]) {
      await assert.rejects(save(), expected);
      assert.deepEqual(readSettings(directory).providers.peonSelection, selection);
    }
    assert.equal((await save()).ok, true);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon save IPC returns transaction rejection without settings or persistence", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const before = readSettings(directory);
    const { save } = saveHarness(directory);
    assert.deepEqual(await save(), { ok: false, error: "Save requires a matching successful Apply." });
    assert.deepEqual(readSettings(directory), before);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon save IPC preserves validation and persistence exceptions", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const { transaction, selection, save } = saveHarness(directory, () => { throw new Error("disk full"); });
    await assert.rejects(save({ provider: "copilot" }), /Invalid Peon provider selection/);
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    await assert.rejects(save(), /disk full/);
    assert.equal(readSettings(directory).providers.peonSelection, null);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon Save durably revokes before writing a changed preference and blocks on failure", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    const trace: string[] = [];
    let fail = true;
    const { transaction, selection, save } = saveHarness(directory, (path, settings) => {
      trace.push("persist");
      writeSettings(path, settings);
    }, async () => {
      trace.push("revoke");
      if (fail) throw Error("Peon authority could not be durably revoked");
    }, undefined, undefined, () => { trace.push("invalidate capture"); });
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    await assert.rejects(save(), /durably revoked/);
    assert.deepEqual(trace, ["invalidate capture", "revoke"]);
    assert.equal(readSettings(directory).providers.peonSelection, null);
    fail = false;
    assert.equal((await save()).ok, true);
    assert.deepEqual(trace, ["invalidate capture", "revoke", "invalidate capture", "revoke", "persist"]);
    assert.equal((await save()).ok, true);
    assert.deepEqual(trace, ["invalidate capture", "revoke", "invalidate capture", "revoke", "persist", "invalidate capture", "persist"]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon Save does not persist when the ready generation changes during revocation", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    let stale = false;
    const { transaction, selection, save } = saveHarness(directory, writeSettings, async () => {
      stale = true;
    }, () => { if (stale) throw Error("Sidecar changed"); });
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    await assert.rejects(save(), /Sidecar changed/);
    assert.equal(readSettings(directory).providers.peonSelection, null);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("Peon Save cannot report success when the ready generation changes during synchronization", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    let stale = false;
    const { transaction, selection, save } = saveHarness(directory, writeSettings, undefined,
      () => { if (stale) throw Error("Sidecar changed"); }, undefined, undefined, async providers => {
        stale = true;
        return Response.json({ appliedRevision: providers.revision, appliedAt: "now", lastApplyError: null });
      });
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    await assert.rejects(save(), /Sidecar changed/);
    assert.deepEqual(readSettings(directory).providers.peonSelection, selection);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("pending settings recovery rejects Peon Save without a revocation or preference write", async () => {
  const directory = mkdtempSync(join(tmpdir(), "peon-save-ipc-"));
  try {
    let effects = 0;
    const { transaction, selection, save } = saveHarness(directory, () => { effects++; }, async () => { effects++; }, () => {}, () => { throw Error("Settings recovery required"); });
    await transaction.verify(selection.provider);
    await transaction.apply(selection);
    await assert.rejects(save(), /Settings recovery required/);
    assert.equal(effects, 0);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
