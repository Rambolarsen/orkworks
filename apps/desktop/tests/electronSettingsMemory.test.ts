import test, { type TestContext } from "node:test";
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  DEFAULT_HOTKEYS,
  DEFAULT_SETTINGS,
  createSettingsRecovery,
  readSettingsWithMigration,
  normalizeProviderSettings,
  peonSelectionMatchesAppliedState,
  readSettings,
  settingsWithPeonSelection,
  settingsPath,
  settingsWithHotkeys,
  validateHotkeys,
  writeSettings,
} from "../electron/settingsMemory.ts";
import type { PeonAppliedState, PeonSelection, ProviderSettings } from "../electron/providerTypes.ts";
import { acceleratorFromKeyboardEvent } from "../src/hotkeyCapture.ts";

async function recoverSettingsForTest(dir: string, persist = writeSettings) {
  return createSettingsRecovery(dir, persist).recover(async () => {}, () => {});
}

test("settings memory returns defaults when settings.json is missing", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const settings = readSettings(dir);
    assert.equal(settings.version, 1);
    assert.deepEqual(settings.hotkeys, DEFAULT_HOTKEYS);
    assert.equal(settings.debug.showSessionIds, false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Peon Apply preparation changes no durable settings and v2 save changes only selection", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const base = readSettings(dir);
    const selection: PeonSelection = { provider: "copilot", model: " gpt-5 " };

    const next = settingsWithPeonSelection(base, selection);

    assert.deepEqual(base.providers.peonSelection, null);
    assert.deepEqual(next.providers.peonSelection, { provider: "copilot", model: "gpt-5" });
    assert.equal(next.providers.peonModel, null);
    assert.deepEqual(next.providers.providers, base.providers.providers);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Peon selection save retains the previous file when persistence fails", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const before = { ...DEFAULT_SETTINGS, providers: { ...DEFAULT_SETTINGS.providers } };
    writeSettings(dir, before);
    const previousFile = readFileSync(settingsPath(dir), "utf8");

    const owner = createSettingsRecovery(dir, () => { throw Error("disk full"); });
    assert.throws(
      () => owner.write(settingsWithPeonSelection(owner.read(), { provider: "copilot", model: "gpt-5" })),
      /disk full/,
    );
    assert.equal(readFileSync(settingsPath(dir), "utf8"), previousFile);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("concurrent settings writers use independent atomic files and leave valid JSON", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  const settingsModule = new URL("../electron/settingsMemory.ts", import.meta.url).href;
  const initial = readSettings(dir);
  initial.debug.showSessionIds = true;
  initial.providers.peonSelection = { provider: "copilot", model: "gpt-5" };
  writeSettings(dir, initial);

  // This is a cross-process atomic-publication test. The same-directory
  // temporary file plus rename protects readers from torn JSON, while the
  // read-modify-write sequence has no cross-process lock or merge guarantee.
  // POSIX and Windows filesystems may differ in replacement/locking details,
  // so assert complete worker updates and preservation of untouched fields,
  // not that every competing counter update survives.
  const script = `import { readSettings, writeSettings } from ${JSON.stringify(settingsModule)};
const dir = process.argv[1];
const worker = Number(process.argv[2]);
for (let i = 0; i < 20; i += 1) {
  for (let attempt = 1; ; attempt += 1) {
    const settings = readSettings(dir);
    if (!settings.debug.showSessionIds || settings.providers.peonSelection?.model !== "gpt-5" || settings.providers.peonSelection?.provider !== "copilot") {
      throw new Error("untouched synthetic settings were lost during contention");
    }
    settings.debug.rendererHealthLogMs = worker * 20 + i;
    try {
      writeSettings(dir, settings);
      break;
    } catch (error) {
      // The synchronous save budget can expire under heavy Windows contention.
      // Allow a fresh attempt with a fresh read, but never retry a failed copy,
      // a non-contention error, or any read that loses untouched settings.
      if (process.platform !== "win32" || attempt >= 5 || error.syscall !== "rename"
        || !["EEXIST", "EPERM", "EBUSY"].includes(error.code)) throw error;
    }
  }
}`;
  try {
    const children = Array.from({ length: 8 }, (_, worker) => spawn(process.execPath, [
      "--experimental-strip-types",
      "--input-type=module",
      "--eval",
      script,
      dir,
      String(worker),
    ]));
    const results = await Promise.all(children.map(async (child) => {
      let stderr = "";
      child.stderr?.setEncoding("utf8").on("data", message => { stderr += message; });
      const [code] = await once(child, "close");
      return { code, stderr };
    }));
    assert.deepEqual(results.map(result => result.code), Array.from({ length: 8 }, () => 0),
      results.map(result => result.stderr).filter(Boolean).join("\n"));
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8")) as {
      debug?: { showSessionIds?: boolean; rendererHealthLogMs?: number };
      providers?: { peonSelection?: PeonSelection | null };
    };
    assert.equal(Number.isInteger(persisted.debug?.rendererHealthLogMs), true);
    assert.ok((persisted.debug?.rendererHealthLogMs ?? -1) >= 0);
    assert.ok((persisted.debug?.rendererHealthLogMs ?? -1) < 160);
    assert.equal(persisted.debug?.showSessionIds, true);
    assert.deepEqual(persisted.providers?.peonSelection, { provider: "copilot", model: "gpt-5" });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

function failSettingsRename(t: TestContext, target: string, failures: number, code: string) {
  const rename = fs.renameSync;
  let attempts = 0;
  const stub = t.mock.method(fs, "renameSync", (source, destination) => {
    if (destination === target && ++attempts <= failures) {
      throw Object.assign(new Error("injected settings rename failure"), { code });
    }
    rename(source, destination);
  });
  syncBuiltinESMExports();
  t.after(() => { stub.mock.restore(); syncBuiltinESMExports(); });
  return () => attempts;
}

test("transient Windows settings rename contention retries only atomic publication", t => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-rename-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const initial = readSettings(dir);
  writeSettings(dir, initial);
  const target = settingsPath(dir);
  const before = readFileSync(target, "utf8");
  const attempts = failSettingsRename(t, target, 2, "EBUSY");
  initial.debug.showSessionIds = true;
  if (process.platform === "win32") {
    writeSettings(dir, initial);
    assert.equal(attempts(), 3);
    assert.equal(readSettings(dir).debug.showSessionIds, true);
  } else {
    assert.throws(() => writeSettings(dir, initial), { code: "EBUSY" });
    assert.equal(attempts(), 1);
    assert.equal(readFileSync(target, "utf8"), before);
  }
  assert.deepEqual(fs.readdirSync(dir), ["settings.json"]);
});

for (const code of ["EBUSY", "EIO"]) {
  test(`settings rename ${code} exhaustion preserves prior bytes without a copy fallback`, t => {
    const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-rename-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const settings = readSettings(dir);
    writeSettings(dir, settings);
    const target = settingsPath(dir);
    const before = readFileSync(target, "utf8");
    const attempts = failSettingsRename(t, target, Infinity, code);
    settings.debug.showSessionIds = true;
    assert.throws(() => writeSettings(dir, settings), { code });
    if (process.platform === "win32" && code === "EBUSY") {
      assert.ok(attempts() >= 1 && attempts() <= 50, "bounded retry count (deadline may stop retries earlier)");
    } else assert.equal(attempts(), 1);
    assert.equal(readFileSync(target, "utf8"), before);
    assert.deepEqual(fs.readdirSync(dir), ["settings.json"]);
  });
}

test("Peon applied identity matching includes the Ollama URL", () => {
  const selection: PeonSelection = {
    provider: "ollama",
    model: "llama3.2:3b",
    ollamaBaseUrl: "https://localhost:11434",
  };
  const applied: PeonAppliedState = {
    provider: "ollama",
    model: "llama3.2:3b",
    ollamaBaseUrl: "https://localhost:11434",
    appliedAt: "2026-08-27T10:00:00Z",
    connectionRevision: 1,
  };

  assert.equal(peonSelectionMatchesAppliedState(selection, applied), true);
  assert.equal(
    peonSelectionMatchesAppliedState(selection, { ...applied, ollamaBaseUrl: "http://localhost:11434" }),
    false,
  );
  assert.equal(
    peonSelectionMatchesAppliedState({ ...selection, model: "other-model" }, applied),
    false,
  );
});

test("settings memory falls back to defaults when settings.json is corrupt", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(settingsPath(dir), "{not json");
    const settings = readSettings(dir);
    assert.deepEqual(settings.hotkeys, DEFAULT_HOTKEYS);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory returns fresh defaults when settings.json is missing or corrupt", () => {
  const missingDir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  const corruptDir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  const originalNewSession = DEFAULT_HOTKEYS.newSession;
  try {
    const missingSettings = readSettings(missingDir);
    missingSettings.hotkeys.newSession = "CmdOrCtrl+Alt+N";

    assert.equal(readSettings(missingDir).hotkeys.newSession, originalNewSession);
    assert.equal(DEFAULT_HOTKEYS.newSession, originalNewSession);

    writeFileSync(settingsPath(corruptDir), "{not json");
    const corruptSettings = readSettings(corruptDir);
    corruptSettings.hotkeys.newSession = "CmdOrCtrl+Alt+N";

    assert.equal(readSettings(corruptDir).hotkeys.newSession, originalNewSession);
    assert.equal(DEFAULT_HOTKEYS.newSession, originalNewSession);
  } finally {
    DEFAULT_HOTKEYS.newSession = originalNewSession;
    rmSync(missingDir, { recursive: true, force: true });
    rmSync(corruptDir, { recursive: true, force: true });
  }
});

test("default settings hotkeys are isolated from default hotkeys and returned settings", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  const originalDefaultHotkeys = { ...DEFAULT_HOTKEYS };
  const originalDefaultSettingsHotkeys = { ...DEFAULT_SETTINGS.hotkeys };
  try {
    assert.notEqual(DEFAULT_SETTINGS.hotkeys, DEFAULT_HOTKEYS);

    const settings = readSettings(dir);
    settings.hotkeys.newSession = "CmdOrCtrl+Alt+N";

    assert.deepEqual(DEFAULT_HOTKEYS, originalDefaultHotkeys);
    assert.deepEqual(DEFAULT_SETTINGS.hotkeys, originalDefaultSettingsHotkeys);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory merges partial persisted hotkeys with defaults", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({ version: 1, hotkeys: { newSession: "CmdOrCtrl+Alt+N" } }),
    );

    const settings = readSettings(dir);

    assert.equal(settings.hotkeys.newSession, "CmdOrCtrl+Alt+N");
    assert.equal(settings.hotkeys.toggleSessionsPanel, DEFAULT_HOTKEYS.toggleSessionsPanel);
    assert.equal(settings.hotkeys.resetLayout, null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory falls back invalid persisted hotkeys to defaults", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        hotkeys: {
          newSession: "NotAKey",
          toggleDetailPanel: "CmdOrCtrl+Alt+D",
        },
      }),
    );

    const settings = readSettings(dir);

    assert.equal(settings.hotkeys.newSession, DEFAULT_HOTKEYS.newSession);
    assert.equal(settings.hotkeys.toggleDetailPanel, "CmdOrCtrl+Alt+D");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory falls back duplicate persisted hotkeys to defaults", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        hotkeys: {
          newSession: "CmdOrCtrl+Shift+S",
          toggleSessionsPanel: "Shift+CmdOrCtrl+S",
          toggleDetailPanel: "CmdOrCtrl+Alt+D",
        },
      }),
    );

    const settings = readSettings(dir);

    assert.equal(settings.hotkeys.newSession, DEFAULT_HOTKEYS.newSession);
    assert.equal(settings.hotkeys.toggleSessionsPanel, DEFAULT_HOTKEYS.toggleSessionsPanel);
    assert.equal(settings.hotkeys.toggleDetailPanel, "CmdOrCtrl+Alt+D");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory writes canonical settings JSON", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeSettings(dir, {
      version: 1,
      hotkeys: {
        ...DEFAULT_HOTKEYS,
        newSession: "CmdOrCtrl+Alt+N",
      },
    });

    const raw = readFileSync(settingsPath(dir), "utf8");
    assert.equal(raw.endsWith("\n"), true);
    assert.equal(JSON.parse(raw).hotkeys.newSession, "CmdOrCtrl+Alt+N");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory preserves future top-level settings sections", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        hotkeys: { newSession: "CmdOrCtrl+Alt+N" },
        ui: { theme: "sepia", density: "compact" },
      }),
    );

    const settings = readSettings(dir);
    assert.deepEqual(settings.ui, { theme: "sepia", density: "compact" });

    writeSettings(dir, {
      ...settings,
      hotkeys: {
        ...settings.hotkeys,
        toggleTerminalPanel: "CmdOrCtrl+Alt+T",
      },
    });

    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.deepEqual(persisted.ui, { theme: "sepia", density: "compact" });
    assert.equal(persisted.hotkeys.newSession, "CmdOrCtrl+Alt+N");
    assert.equal(persisted.hotkeys.toggleTerminalPanel, "CmdOrCtrl+Alt+T");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory normalizes debug settings and preserves persisted showSessionIds", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        debug: { showSessionIds: true },
      }),
    );

    const settings = readSettings(dir);

    assert.deepEqual(settings.debug, { showSessionIds: true, rendererHealthLogMs: 0 });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settingsWithHotkeys returns one canonical settings object for validation menu and disk", () => {
  const baseSettings = {
    version: 1 as const,
    hotkeys: DEFAULT_HOTKEYS,
    ui: { theme: "sepia" },
  };

  const nextSettings = settingsWithHotkeys(baseSettings, {
    ...DEFAULT_HOTKEYS,
    newSession: "  CmdOrCtrl+Alt+N  ",
    resetLayout: {},
  });

  assert.equal(nextSettings.hotkeys.newSession, "CmdOrCtrl+Alt+N");
  assert.equal(nextSettings.hotkeys.resetLayout, null);
  assert.deepEqual(nextSettings.ui, { theme: "sepia" });
  assert.deepEqual(validateHotkeys(nextSettings.hotkeys), { ok: true, errors: {} });
});

test("settingsWithHotkeys preserves invalid save payloads for validation", () => {
  const nextSettings = settingsWithHotkeys(DEFAULT_SETTINGS, {
    ...DEFAULT_HOTKEYS,
    newSession: "N",
    toggleDetailPanel: "",
  });

  assert.equal(nextSettings.hotkeys.newSession, "N");
  assert.equal(nextSettings.hotkeys.toggleDetailPanel, "");

  const result = validateHotkeys(nextSettings.hotkeys);
  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.newSession, ["Shortcut must include a modifier."]);
  assert.deepEqual(result.errors.toggleDetailPanel, ["Shortcut is required."]);
});

test("settingsWithHotkeys preserves duplicate save payloads for validation", () => {
  const nextSettings = settingsWithHotkeys(DEFAULT_SETTINGS, {
    ...DEFAULT_HOTKEYS,
    toggleSessionsPanel: "  CmdOrCtrl+N  ",
  });

  assert.equal(nextSettings.hotkeys.toggleSessionsPanel, "CmdOrCtrl+N");

  const result = validateHotkeys(nextSettings.hotkeys);
  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.toggleSessionsPanel, ["Duplicate shortcut also used by New Session."]);
});

test("validateHotkeys rejects duplicates", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    toggleSessionsPanel: DEFAULT_HOTKEYS.newSession,
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.toggleSessionsPanel, ["Duplicate shortcut also used by New Session."]);
});

test("validateHotkeys rejects duplicates with reordered modifiers", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    newSession: "Shift+CmdOrCtrl+S",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.toggleSessionsPanel, ["Duplicate shortcut also used by New Session."]);
});

test("validateHotkeys rejects duplicate canonical modifiers", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    newSession: "CmdOrCtrl+CmdOrCtrl+Shift+S",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.newSession, ['Shortcut contains duplicate modifier "CmdOrCtrl".']);
});

test("validateHotkeys rejects invalid syntax and required empty values", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    newSession: "",
    toggleDetailPanel: "CmdOrCtrl+",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.newSession, ["Shortcut is required."]);
  assert.deepEqual(result.errors.toggleDetailPanel, ["Shortcut must include a non-modifier key."]);
});

test("validateHotkeys rejects malformed separator syntax", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    toggleDetailPanel: "CmdOrCtrl++N",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.toggleDetailPanel, ["Shortcut has invalid separator syntax."]);
});

test("validateHotkeys rejects trailing separator syntax", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    toggleDetailPanel: "CmdOrCtrl+N+",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.toggleDetailPanel, ["Shortcut has invalid separator syntax."]);
});

test("validateHotkeys rejects unmodified ordinary keys", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    newSession: "N",
    toggleDetailPanel: "A",
  });

  assert.equal(result.ok, false);
  assert.deepEqual(result.errors.newSession, ["Shortcut must include a modifier."]);
  assert.deepEqual(result.errors.toggleDetailPanel, ["Shortcut must include a modifier."]);
});

test("validateHotkeys allows optional resetLayout to be unset", () => {
  const result = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    resetLayout: null,
  });

  assert.deepEqual(result, { ok: true, errors: {} });
});

test("settings memory seeds default provider settings", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const settings = readSettings(dir);
    assert.deepEqual(settings.providers, {
      version: 2,
      revision: 0,
      peonSelection: null,
      peonModel: null,
      ollamaBaseUrl: "http://127.0.0.1:11434",
      providers: [
        { id: "opencode", enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null, model: null },
        { id: "claude-code", enabled: true, fallbackOrder: 1, defaultState: "unknown", overrideState: null, model: null },
        { id: "codex", enabled: true, fallbackOrder: 2, defaultState: "unknown", overrideState: null, model: null },
        { id: "copilot", enabled: true, fallbackOrder: 3, defaultState: "unknown", overrideState: null, model: null },
        { id: "ollama", enabled: true, fallbackOrder: 4, defaultState: "unknown", overrideState: null, model: null },
      ],
    } satisfies ProviderSettings);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("retired Aider selection is cleared without selecting another provider or losing custom settings", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const original = JSON.stringify({
      ...DEFAULT_SETTINGS,
      providers: {
        ...DEFAULT_SETTINGS.providers,
        revision: 8,
        peonSelection: { provider: "aider", model: "old-model" },
        providers: [
          { id: "aider", harnessId: "aider", origin: "override", model: "old-model" },
          { id: "local-tool", harnessId: "local-tool", origin: "custom", model: "keep-me" },
        ],
      },
    });
    writeFileSync(settingsPath(dir), original);
    const loaded = readSettingsWithMigration(dir);
    assert.equal(loaded.migrated, true);
    assert.equal(loaded.settings.providers.peonSelection, null);
    assert.equal(readFileSync(settingsPath(dir), "utf8"), original);

    const { providers } = await recoverSettingsForTest(dir);
    assert.equal(providers.revision, 8);
    assert.equal(providers.providers.some(({ id }) => id === "aider"), false);
    assert.equal(providers.providers.find(({ id }) => id === "local-tool")?.model, "keep-me");
    assert.equal(readSettingsWithMigration(dir).migrated, false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("startup migration canonicalizes legacy Copilot and removes retired Gemini", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 1,
          revision: 7,
          peonModel: null,
          ollamaBaseUrl: "http://127.0.0.1:11434",
          providers: [
            { id: "gemini", enabled: true, fallbackOrder: 3, defaultState: "unknown", overrideState: null },
            { id: "gh-copilot", enabled: true, fallbackOrder: 5, defaultState: "unknown", overrideState: null },
          ],
        },
      }),
    );

    const settings = await recoverSettingsForTest(dir);

    assert.equal(settings.providers.revision, 7);
    assert.equal(settings.providers.providers.some((provider) => provider.id === "gemini"), false);
    assert.equal(settings.providers.providers.some((provider) => provider.id === "gh-copilot"), false);
    assert.equal(settings.providers.providers.find((provider) => provider.id === "copilot")?.enabled, true);
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.equal(persisted.providers.providers.some((provider: { id: string }) => provider.id === "gh-copilot"), false);
    assert.equal(persisted.providers.providers.some((provider: { id: string }) => provider.id === "gemini"), false);
    assert.equal(persisted.providers.providers.find((provider: { id: string }) => provider.id === "copilot")?.enabled, true);
    const firstPersistedValue = readFileSync(settingsPath(dir), "utf8");
    await recoverSettingsForTest(dir);
    assert.equal(readFileSync(settingsPath(dir), "utf8"), firstPersistedValue);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("startup migration preserves canonical Copilot when legacy duplicate exists", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 1,
          revision: 7,
          peonModel: null,
          ollamaBaseUrl: "http://127.0.0.1:11434",
          providers: [
            { id: "copilot", enabled: false, fallbackOrder: 1, defaultState: "unknown", overrideState: null },
            { id: "gh-copilot", enabled: true, fallbackOrder: 5, defaultState: "unknown", overrideState: null },
          ],
        },
      }),
    );

    const settings = await recoverSettingsForTest(dir);

    assert.deepEqual(
      settings.providers.providers.filter((provider) => provider.id === "copilot"),
      [{ id: "copilot", model: null, enabled: false, fallbackOrder: 2, defaultState: "unknown", overrideState: null }],
    );
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.equal(persisted.providers.providers.filter((provider: { id: string }) => provider.id === "copilot").length, 1);
    assert.equal(persisted.providers.providers.some((provider: { id: string }) => provider.id === "gh-copilot"), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("startup migration removes a user-modified Gemini entry", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const raw = JSON.stringify({
      version: 1,
      providers: {
        version: 1,
        revision: 7,
        peonModel: null,
        ollamaBaseUrl: "http://127.0.0.1:11434",
        providers: [{ id: "gemini", enabled: true, fallbackOrder: 8, defaultState: "unknown", overrideState: null }],
      },
    });
    writeFileSync(settingsPath(dir), raw);

    const settings = await recoverSettingsForTest(dir);

    assert.equal(settings.providers.providers.some((provider) => provider.id === "gemini"), false);
    assert.notEqual(readFileSync(settingsPath(dir), "utf8"), raw);
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.equal(persisted.providers.providers.some((provider: { id: string }) => provider.id === "gemini"), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("startup migration continues with repaired settings when persistence fails", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 1,
          revision: 7,
          peonModel: null,
          ollamaBaseUrl: "http://127.0.0.1:11434",
          providers: [{ id: "gemini", enabled: true, fallbackOrder: 8, defaultState: "unknown", overrideState: null }],
        },
      }),
    );
    let writes = 0;
    const owner = createSettingsRecovery(dir, () => {
      writes += 1;
      throw new Error("disk full");
    });
    const settings = owner.read();
    await assert.rejects(owner.recover(async () => {}, () => {}), /disk full/);
    assert.equal(owner.pending(), true);
    assert.equal(writes, 1);
    assert.equal(settings.providers.providers.some((provider) => provider.id === "gemini"), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory normalizes malformed provider payloads", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 99,
          revision: 4.7,
          providers: [
            { id: "claude-code", enabled: "yes", fallbackOrder: -10, defaultState: "bad", overrideState: "capped" },
            { id: "unknown-provider", enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
          ],
        },
      }),
    );

    const settings = readSettings(dir);
    assert.equal(settings.providers.version, 2);
    assert.equal(settings.providers.revision, 4);
    assert.deepEqual(settings.providers.providers.map((entry) => entry.id), ["claude-code", "opencode", "codex", "copilot", "ollama"]);
    assert.equal(settings.providers.providers[0].enabled, true);
    assert.equal(settings.providers.providers[0].fallbackOrder, 0);
    assert.equal(settings.providers.providers[0].defaultState, "unknown");
    assert.equal(settings.providers.providers[0].overrideState, "capped");
    assert.equal(settings.providers.providers[0].model, null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory normalizes persisted provider models", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          providers: [
            { id: "claude-code", enabled: false, fallbackOrder: 4, defaultState: "healthy", overrideState: "capped", model: "  llama3  " },
            { id: "codex", model: "   " },
            { id: "copilot", model: 42 },
          ],
        },
      }),
    );

    const settings = readSettings(dir);

    assert.deepEqual(settings.providers.providers.find((entry) => entry.id === "claude-code"), {
      id: "claude-code",
      enabled: false,
      fallbackOrder: 3,
      defaultState: "healthy",
      overrideState: "capped",
      model: "llama3",
    });
    assert.deepEqual(settings.providers.providers.find((entry) => entry.id === "codex"), {
      id: "codex",
      enabled: true,
      fallbackOrder: 1,
      defaultState: "unknown",
      overrideState: null,
      model: null,
    });
    assert.deepEqual(settings.providers.providers.find((entry) => entry.id === "copilot"), {
      id: "copilot",
      enabled: true,
      fallbackOrder: 2,
      defaultState: "unknown",
      overrideState: null,
      model: null,
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory preserves normalized provider model through save then read", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeSettings(dir, {
      ...DEFAULT_SETTINGS,
      providers: {
        ...DEFAULT_SETTINGS.providers,
        providers: DEFAULT_SETTINGS.providers.providers.map((entry) =>
          entry.id === "ollama" ? { ...entry, model: "  llama3  " } : entry,
        ),
      },
    });

    const settings = readSettings(dir);

    assert.deepEqual(settings.providers.providers.find((entry) => entry.id === "ollama"), {
      id: "ollama",
      enabled: true,
      fallbackOrder: 4,
      defaultState: "unknown",
      overrideState: null,
      model: "llama3",
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory keeps legacy top-level peonModel migration separate from provider models", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          peonModel: "legacy-model",
          providers: [{ id: "opencode", model: "provider-model" }],
        },
      }),
    );

    const settings = readSettings(dir);

    assert.equal(settings.providers.peonModel, "legacy-model");
    assert.equal(settings.providers.providers.find((entry) => entry.id === "opencode")?.model, "provider-model");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("provider settings migrate one unambiguous provider model to peonSelection", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 1,
          revision: 9,
          peonModel: null,
          ollamaBaseUrl: " http://127.0.0.1:11434/ ",
          providers: [
            { id: "copilot", model: "  gpt-5  ", enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
            { id: "ollama", model: null, enabled: true, fallbackOrder: 1, defaultState: "unknown", overrideState: null },
          ],
        },
      }),
    );

    const settings = await recoverSettingsForTest(dir);

    assert.deepEqual(settings.providers.peonSelection, {
      provider: "copilot",
      model: "gpt-5",
    });
    assert.equal(settings.providers.version, 2);
    assert.equal(settings.providers.revision, 9);
    assert.equal(settings.providers.ollamaBaseUrl, "http://127.0.0.1:11434");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("provider settings migration is idempotent and does not increment revision", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(
      settingsPath(dir),
      JSON.stringify({
        version: 1,
        providers: {
          version: 1,
          revision: 4,
          providers: [{ id: "ollama", model: " llama3.2:3b ", enabled: true, fallbackOrder: 0, defaultState: "unknown", overrideState: null }],
        },
      }),
    );

    await recoverSettingsForTest(dir);
    const first = readFileSync(settingsPath(dir), "utf8");
    await recoverSettingsForTest(dir);

    assert.equal(readFileSync(settingsPath(dir), "utf8"), first);
    assert.equal(JSON.parse(first).providers.revision, 4);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("startup migration writes normalized v2 selections only once and preserves provider fields", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(settingsPath(dir), JSON.stringify({
      version: 1,
      providers: {
        version: 2,
        revision: 11,
        peonSelection: { provider: "copilot", model: "  gpt-5  " },
        ollamaBaseUrl: " http://127.0.0.1:11434/ ",
        providers: [{
          id: "copilot", model: "  gpt-5  ", enabled: false, fallbackOrder: 4,
          defaultState: "capped", overrideState: "degraded",
        }, {
          id: "ollama", model: null, enabled: true, fallbackOrder: 5,
          defaultState: "healthy", overrideState: "capped",
        }],
      },
    }));
    let writes = 0;
    const persist = (path: string, settings: typeof DEFAULT_SETTINGS) => {
      writes += 1;
      writeSettings(path, settings);
    };
    const first = await recoverSettingsForTest(dir, persist);
    assert.equal(writes, 1);
    assert.deepEqual(first.providers.peonSelection, { provider: "copilot", model: "gpt-5" });
    assert.deepEqual(first.providers.providers.find(({ id }) => id === "copilot"), {
      id: "copilot", model: "gpt-5", enabled: false, fallbackOrder: 3,
      defaultState: "capped", overrideState: "degraded",
    });
    assert.deepEqual(first.providers.providers.find(({ id }) => id === "ollama"), {
      id: "ollama", model: null, enabled: true, fallbackOrder: 4,
      defaultState: "healthy", overrideState: "capped",
    });
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.deepEqual(persisted.providers.providers.find(({ id }: { id: string }) => id === "ollama"), {
      id: "ollama", model: null, enabled: true, fallbackOrder: 4,
      defaultState: "healthy", overrideState: "capped",
    });
    await recoverSettingsForTest(dir, persist);
    assert.equal(writes, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Electron Ollama URL validation rejects paths, queries, and fragments like Rust", () => {
  const invalid = [
    "http://127.0.0.1:11434/api",
    "http://127.0.0.1:11434?x=1",
    "http://127.0.0.1:11434#fragment",
  ];
  for (const value of invalid) {
    const settings = normalizeProviderSettings({ version: 2, peonSelection: { provider: "ollama", model: "llama", ollamaBaseUrl: value } });
    assert.equal(settings.peonSelection, null, value);
  }
  const valid = normalizeProviderSettings({ version: 2, peonSelection: { provider: "ollama", model: "llama", ollamaBaseUrl: " HTTPS://LOCALHOST:11434/ " } });
  assert.deepEqual(valid.peonSelection, { provider: "ollama", model: "llama", ollamaBaseUrl: "https://localhost:11434" });
  const multipleTrailingSlashes = normalizeProviderSettings({ version: 2, peonSelection: { provider: "ollama", model: "llama", ollamaBaseUrl: "http://localhost:11434//" } });
  assert.deepEqual(multipleTrailingSlashes.peonSelection, { provider: "ollama", model: "llama", ollamaBaseUrl: "http://localhost:11434" });
});

test("provider settings do not migrate multiple provider models or a global-only model", () => {
  const multiple = normalizeProviderSettings({
    version: 1,
    revision: 2,
    peonModel: null,
    providers: [
      { id: "copilot", model: "one", enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
      { id: "ollama", model: "two", enabled: true, fallbackOrder: 1, defaultState: "healthy", overrideState: null },
    ],
  });
  const globalOnly = normalizeProviderSettings({
    version: 1,
    revision: 3,
    peonModel: "global",
    providers: [{ id: "copilot", model: null, enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null }],
  });

  assert.equal(multiple.peonSelection, null);
  assert.equal(globalOnly.peonSelection, null);
});

test("provider settings ignore invalid and retired provider models during migration", () => {
  const settings = normalizeProviderSettings({
    version: 1,
    revision: 1,
    providers: [
      { id: "gemini", model: "retired", enabled: true, fallbackOrder: 0, defaultState: "healthy", overrideState: null },
      { id: "not-a-provider", model: "invalid", enabled: true, fallbackOrder: 1, defaultState: "healthy", overrideState: null },
    ],
  });

  assert.equal(settings.peonSelection, null);
  assert.equal(settings.providers.some(({ id }) => id === "gemini"), false);
  assert.equal(settings.providers.some(({ id }) => id === "not-a-provider"), false);
});

test("settings memory preserves provider revisions and canonical fallback order on write", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeSettings(dir, {
      ...DEFAULT_SETTINGS,
      providers: {
        version: 1,
        revision: 7,
        peonModel: "sonnet",
        providers: [
          { id: "claude-code", enabled: true, fallbackOrder: 9, defaultState: "healthy", overrideState: null, model: null },
          { id: "opencode", enabled: false, fallbackOrder: 2, defaultState: "capped", overrideState: null, model: null },
        ],
      },
    });

    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.equal(persisted.providers.revision, 7);
    assert.deepEqual(
      persisted.providers.providers.map((entry: { id: string; fallbackOrder: number }) => [entry.id, entry.fallbackOrder]),
      [["codex", 0], ["opencode", 1], ["copilot", 2], ["ollama", 3], ["claude-code", 4]],
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("settings memory preserves projected custom providers across write and read", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    const settings = readSettings(dir);
    settings.providers.providers.push({
      id: "copilot-local",
      harnessId: "copilot-local",
      origin: "custom",
      model: "local-model",
      enabled: false,
      fallbackOrder: 0,
      defaultState: "degraded",
      overrideState: "capped",
    });

    writeSettings(dir, settings);
    const reloaded = readSettings(dir);
    assert.deepEqual(
      reloaded.providers.providers.find((entry) => entry.id === "copilot-local"),
      {
        id: "copilot-local",
        harnessId: "copilot-local",
        origin: "custom",
        model: "local-model",
        enabled: false,
        fallbackOrder: 0,
        defaultState: "degraded",
        overrideState: "capped",
      },
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("obsolete capacity shortcut does not conflict with a retained shortcut", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-retired-capacity-"));
  try {
    writeFileSync(join(dir, "settings.json"), JSON.stringify({ version: 1, hotkeys: {
      newSession: "CmdOrCtrl+Shift+C", toggleCapacityPanel: "CmdOrCtrl+Shift+C",
    } }));
    const settings = readSettings(dir);
    assert.equal(settings.hotkeys.newSession, "CmdOrCtrl+Shift+C");
    assert.equal("toggleCapacityPanel" in settings.hotkeys, false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("retention settings default to staged v2 values and migrate legacy maxAgeDays", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-retention-migration-"));
  try {
    assert.deepEqual(readSettings(dir).retention, {
      version: 2,
      autoArchiveAfterDays: 7,
      autoArchiveActiveSessions: true,
      deleteArchivedAfterDays: 30,
    });

    // Legacy 0/0 defaults upgrade to staged v2 defaults.
    writeFileSync(settingsPath(dir), JSON.stringify({
      version: 1,
      retention: { maxSessions: 0, maxAgeDays: 0 },
    }));
    assert.deepEqual(readSettings(dir).retention, {
      version: 2,
      autoArchiveAfterDays: 7,
      autoArchiveActiveSessions: true,
      deleteArchivedAfterDays: 30,
    });

    // Explicit legacy maxAgeDays > 0 is preserved as deleteArchivedAfterDays.
    writeFileSync(settingsPath(dir), JSON.stringify({
      version: 1,
      retention: { maxSessions: 50, maxAgeDays: 90 },
    }));
    const migrated = readSettings(dir);
    assert.deepEqual(migrated.retention, {
      version: 2,
      autoArchiveAfterDays: 7,
      autoArchiveActiveSessions: true,
      deleteArchivedAfterDays: 90,
    });
    assert.equal("maxSessions" in migrated.retention, false);
    assert.equal("maxAgeDays" in migrated.retention, false);

    // Next settings write persists v2 shape; explicit 0 values are preserved.
    writeSettings(dir, {
      ...migrated,
      retention: {
        version: 2,
        autoArchiveAfterDays: 0,
        autoArchiveActiveSessions: false,
        deleteArchivedAfterDays: 0,
      },
    });
    const persisted = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    assert.deepEqual(persisted.retention, {
      version: 2,
      autoArchiveAfterDays: 0,
      autoArchiveActiveSessions: false,
      deleteArchivedAfterDays: 0,
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});


test("upgrade keeps an older shortcut that already uses the Jump default", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(settingsPath(dir), JSON.stringify({ version: 1, hotkeys: { ...DEFAULT_HOTKEYS, jumpToSession: undefined, toggleSessionsPanel: "CmdOrCtrl+P" } }));
    const settings = readSettings(dir);
    assert.equal(settings.hotkeys.toggleSessionsPanel, "CmdOrCtrl+P");
    assert.equal(settings.hotkeys.jumpToSession, null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("upgrade assigns Jump default when its chord is free", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(settingsPath(dir), JSON.stringify({ version: 1, hotkeys: { newSession: "CmdOrCtrl+N" } }));
    assert.equal(readSettings(dir).hotkeys.jumpToSession, "CmdOrCtrl+P");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});


test("duplicate repair restores Jump default after resetting the other action", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-"));
  try {
    writeFileSync(settingsPath(dir), JSON.stringify({ version: 1, hotkeys: {
      ...DEFAULT_HOTKEYS, toggleRecommendationsPanel: "CmdOrCtrl+P", jumpToSession: "CmdOrCtrl+P",
    } }));
    const settings = readSettings(dir);
    assert.equal(settings.hotkeys.toggleRecommendationsPanel, DEFAULT_HOTKEYS.toggleRecommendationsPanel);
    assert.equal(settings.hotkeys.jumpToSession, DEFAULT_HOTKEYS.jumpToSession);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});


test("read-only backup recovery does not erase original primary provenance", () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-recovery-"));
  try {
    const primary = settingsPath(dir);
    writeSettings(dir, settingsWithPeonSelection(DEFAULT_SETTINGS, { provider: "ollama", model: "synthetic-old", ollamaBaseUrl: "http://127.0.0.1:11434" }));
    const backup = readFileSync(primary, "utf8");
    writeFileSync(primary + ".backup", backup);
    writeFileSync(primary, "malformed-primary");
    assert.equal(readSettings(dir).providers.peonSelection?.model, "synthetic-old");
    assert.equal(readFileSync(primary, "utf8"), "malformed-primary");
    assert.equal(readFileSync(primary + ".backup", "utf8"), backup);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("deferred settings recovery remains pending across failed revocation, failure to publish and restart", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-recovery-"));
  try {
    const primary = settingsPath(dir);
    const saved = settingsWithPeonSelection(DEFAULT_SETTINGS, { provider: "ollama", model: "synthetic-old", ollamaBaseUrl: "http://127.0.0.1:11434" });
    writeSettings(dir, saved);
    const backup = readFileSync(primary, "utf8");
    writeFileSync(primary + ".backup", backup);
    writeFileSync(primary, "bad-primary");
    const owner = createSettingsRecovery(dir);
    assert.equal(readSettingsWithMigration(dir).source, "backup");
    assert.equal(owner.read().providers.peonSelection?.model, "synthetic-old");
    assert.equal(owner.pending(), true);
    assert.throws(() => owner.write(saved), /durable Peon revocation/);
    await assert.rejects(owner.recover(async () => { throw Error("revocation denied"); }, () => {}), /revocation denied/);
    assert.equal(readFileSync(primary, "utf8"), "bad-primary");
    assert.equal(createSettingsRecovery(dir).pending(), true);

    let revoked = 0;
    const failure = createSettingsRecovery(dir, () => { throw Error("disk full"); });
    await assert.rejects(failure.recover(async () => { revoked++; }, () => {}), /disk full/);
    assert.equal(revoked, 1);
    assert.equal(failure.pending(), true);
    assert.equal(readFileSync(primary, "utf8"), "bad-primary");
    assert.equal(createSettingsRecovery(dir).pending(), true);

    const restart = createSettingsRecovery(dir);
    await restart.recover(async () => {
      revoked++;
      assert.equal(readFileSync(primary, "utf8"), "bad-primary");
    }, () => {});
    assert.equal(revoked, 2);
    assert.equal(restart.pending(), false);
    assert.equal(readSettingsWithMigration(dir).source, "primary");
    assert.equal(readFileSync(primary + ".backup", "utf8"), backup);
    const ordinary = createSettingsRecovery(dir);
    await ordinary.recover(async () => { assert.fail("ordinary primary must not revoke"); }, () => {});
    assert.equal(ordinary.pending(), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("missing or ambiguous settings, stale generation and a changed recovery candidate cannot publish", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-recovery-"));
  try {
    const primary = settingsPath(dir);
    const owner = createSettingsRecovery(dir);
    assert.equal(readSettingsWithMigration(dir).source, "defaults");
    assert.equal(owner.pending(), true);
    let stale = false;
    await assert.rejects(owner.recover(async () => { stale = true; }, () => {
      if (stale) throw Error("Sidecar changed");
    }), /Sidecar changed/);
    assert.throws(() => readFileSync(primary), { code: "ENOENT" });
    assert.equal(createSettingsRecovery(dir).pending(), true);
    stale = false;
    await assert.rejects(owner.recover(async () => {
      writeSettings(dir, settingsWithPeonSelection(DEFAULT_SETTINGS, { provider: "ollama", model: "different", ollamaBaseUrl: "http://127.0.0.1:11434" }));
    }, () => {}), /Settings changed during recovery/);
    assert.equal(owner.pending(), true);
    assert.equal(readSettings(dir).providers.peonSelection?.model, "different");
    assert.throws(() => owner.write(DEFAULT_SETTINGS), /durable Peon revocation/);
    await owner.recover(async () => {}, () => {});
    assert.equal(owner.pending(), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a primary with canonical provider settings but missing required desktop fields is still pending", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-recovery-"));
  try {
    const primary = settingsPath(dir);
    writeSettings(dir, DEFAULT_SETTINGS);
    const raw = JSON.parse(readFileSync(primary, "utf8"));
    delete raw.hotkeys;
    const incomplete = JSON.stringify(raw);
    writeFileSync(primary, incomplete);
    const owner = createSettingsRecovery(dir);
    assert.equal(readSettingsWithMigration(dir).source, "primary");
    assert.equal(owner.pending(), true);
    assert.equal(readFileSync(primary, "utf8"), incomplete);
    let revocations = 0;
    await owner.recover(async () => { revocations++; }, () => {});
    assert.equal(revocations, 1);
    assert.equal(owner.pending(), false);
    assert.deepEqual(owner.read().hotkeys, DEFAULT_HOTKEYS);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("new optional triage and view shortcuts default to unset, preserve existing saved chords, and reject duplicates, reserved OS/Electron chords, and native terminal chords", () => {
  const addedOptional = [
    "openReview",
    "openChanges",
    "toggleActionsPanel",
    "nextAction",
    "jumpToNextAttentionSession",
  ] as const;

  for (const action of addedOptional) {
    assert.equal(DEFAULT_HOTKEYS[action], null);
  }

  // Upgrade from a canonical pre-PR settings.json lacking the 5 new keys preserves all existing chords
  // intact WITHOUT marking the file migrated or triggering Peon settings recovery.
  const dir = mkdtempSync(join(tmpdir(), "orkworks-settings-upgrade-"));
  try {
    writeSettings(dir, {
      ...DEFAULT_SETTINGS,
      hotkeys: {
        ...DEFAULT_HOTKEYS,
        newSession: "CmdOrCtrl+Alt+N",
        toggleSessionsPanel: "CmdOrCtrl+Alt+S",
        toggleDetailPanel: "CmdOrCtrl+Alt+D",
        toggleTerminalPanel: "CmdOrCtrl+Alt+T",
        toggleRecommendationsPanel: "CmdOrCtrl+Alt+R",
        resetLayout: null,
        jumpToSession: "CmdOrCtrl+P",
      },
    });
    const preUpgrade = JSON.parse(readFileSync(settingsPath(dir), "utf8"));
    for (const action of addedOptional) {
      delete preUpgrade.hotkeys[action];
    }
    writeFileSync(settingsPath(dir), `${JSON.stringify(preUpgrade, null, 2)}\n`);

    const load = readSettingsWithMigration(dir);
    assert.equal(load.source, "primary");
    assert.equal(load.migrated, false, "absent default-null optional shortcuts must not trigger settings migration");
    assert.equal(createSettingsRecovery(dir).pending(), false, "absent default-null optional shortcuts must not trigger Peon recovery");
    assert.equal(load.settings.hotkeys.newSession, "CmdOrCtrl+Alt+N");
    assert.equal(load.settings.hotkeys.jumpToSession, "CmdOrCtrl+P");
    for (const action of addedOptional) {
      assert.equal(load.settings.hotkeys[action], null);
    }

    // Conversely, a malformed value present on one of the new keys still triggers migration/recovery.
    preUpgrade.hotkeys.openReview = "NotValidKey";
    writeFileSync(settingsPath(dir), `${JSON.stringify(preUpgrade, null, 2)}\n`);
    assert.equal(readSettingsWithMigration(dir).migrated, true);
    assert.equal(createSettingsRecovery(dir).pending(), true);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  // Valid custom assignments pass.
  const valid = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    openReview: "CmdOrCtrl+Shift+V",
    openChanges: "CmdOrCtrl+Shift+G",
    toggleActionsPanel: "CmdOrCtrl+Shift+A",
    nextAction: "CmdOrCtrl+Shift+N",
    jumpToNextAttentionSession: "CmdOrCtrl+Alt+J",
  });
  assert.deepEqual(valid, { ok: true, errors: {} });

  // Duplicates among new and existing shortcuts are rejected.
  const duplicate = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    openReview: "CmdOrCtrl+Shift+G",
    openChanges: "CmdOrCtrl+Shift+G",
  });
  assert.equal(duplicate.ok, false);
  assert.match(duplicate.errors.openChanges?.[0] ?? "", /Duplicate shortcut/);

  // Reserved OS/Electron chords and native terminal control chords are rejected.
  const reserved = validateHotkeys({
    ...DEFAULT_HOTKEYS,
    openReview: "CmdOrCtrl+C",
    openChanges: "CmdOrCtrl+Q",
    toggleActionsPanel: "Control+C",
    nextAction: "Ctrl+D",
    jumpToNextAttentionSession: "CmdOrCtrl+R",
  });
  assert.equal(reserved.ok, false);
  assert.match(reserved.errors.openReview?.[0] ?? "", /reserved/i);
  assert.match(reserved.errors.openChanges?.[0] ?? "", /reserved/i);
  assert.match(reserved.errors.toggleActionsPanel?.[0] ?? "", /terminal/i);
  assert.match(reserved.errors.nextAction?.[0] ?? "", /terminal/i);
  assert.match(reserved.errors.jumpToNextAttentionSession?.[0] ?? "", /reserved/i);

  // Captured Ctrl+<terminal chord> emits CmdOrCtrl+<key>, which resolves to Control on Linux/Windows.
  const captureCtrl = (key: string) =>
    acceleratorFromKeyboardEvent({
      key,
      metaKey: false,
      ctrlKey: true,
      altKey: false,
      shiftKey: false,
      preventDefault() {},
      stopPropagation() {},
    } as KeyboardEvent);

  const capturedTerminalChords = {
    ...DEFAULT_HOTKEYS,
    openReview: captureCtrl("d"),
    openChanges: captureCtrl("l"),
    toggleActionsPanel: captureCtrl("e"),
    nextAction: captureCtrl("k"),
    jumpToNextAttentionSession: captureCtrl("u"),
  };
  assert.equal(capturedTerminalChords.openReview, "CmdOrCtrl+D");

  for (const platform of ["linux", "win32"] as const) {
    assert.deepEqual(validateHotkeys(DEFAULT_HOTKEYS, platform), { ok: true, errors: {} });
    const platformConflict = validateHotkeys(capturedTerminalChords, platform);
    assert.equal(platformConflict.ok, false);
    assert.match(platformConflict.errors.openReview?.[0] ?? "", /terminal/i);
    assert.match(platformConflict.errors.openChanges?.[0] ?? "", /terminal/i);
    assert.match(platformConflict.errors.toggleActionsPanel?.[0] ?? "", /terminal/i);
    assert.match(platformConflict.errors.nextAction?.[0] ?? "", /terminal/i);
    assert.match(platformConflict.errors.jumpToNextAttentionSession?.[0] ?? "", /terminal/i);
  }

  // On macOS, CmdOrCtrl+D binds Command+D (not Control+D), while explicit Control+D stays blocked.
  assert.deepEqual(validateHotkeys(capturedTerminalChords, "darwin"), { ok: true, errors: {} });
  const macExplicitControl = validateHotkeys({ ...DEFAULT_HOTKEYS, openReview: "Control+D" }, "darwin");
  assert.equal(macExplicitControl.ok, false);
  assert.match(macExplicitControl.errors.openReview?.[0] ?? "", /terminal/i);
});
