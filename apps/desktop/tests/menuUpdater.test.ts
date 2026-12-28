import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { DEFAULT_SETTINGS } from "../electron/settingsMemory.ts";
import { buildMenuTemplate, findMenuItem } from "../electron/menuTemplate.ts";

const app = await readFile(new URL("../src/App.tsx", import.meta.url), "utf8");

test("Help reopens Getting Started locally except during hotkey capture", () => {
  for (const capturing of [false, true]) {
    const commands: string[] = [];
    const template = buildMenuTemplate({
      appName: "OrkWorks",
      openExternal: () => assert.fail("the guide stays in the app"),
      platform: "win32",
      settings: DEFAULT_SETTINGS,
      isHotkeyCaptureActive: () => capturing,
      sendCommand: command => commands.push(command.action),
    });
    const help = template.find(item => item.role === "help" || item.label === "Help");
    assert.ok(Array.isArray(help?.submenu));
    const item = findMenuItem(help.submenu, "getting-started");
    assert.equal(item?.label, "Getting Started");
    assert.equal(item.enabled, !capturing);
    item.click?.({} as never, {} as never, {} as never);
    assert.deepEqual(commands, capturing ? [] : ["getting-started"]);
  }
});

test("Help menu exposes the shared update check command", () => {
  const commands: Array<{ action: string; panelId?: string }> = [];
  const template = buildMenuTemplate({
    appName: "OrkWorks",
    openExternal: () => {},
    platform: "linux",
    settings: DEFAULT_SETTINGS,
    sendCommand: (command) => commands.push(command),
  });
  const item = findMenuItem(template, "check-for-updates");

  assert.equal(item?.label, "Check for updates");
  item?.click?.({} as never, {} as never, {} as never);
  assert.deepEqual(commands, [{ action: "check-for-updates" }]);
  assert.match(app, /check-for-updates[\s\S]*checkForUpdates/);
});

test("update checks are suppressed during hotkey capture", () => {
  const commands: Array<{ action: string; panelId?: string }> = [];
  const template = buildMenuTemplate({
    appName: "OrkWorks",
    openExternal: () => {},
    platform: "linux",
    settings: DEFAULT_SETTINGS,
    isHotkeyCaptureActive: () => true,
    sendCommand: (command) => commands.push(command),
  });
  const item = findMenuItem(template, "check-for-updates");

  assert.equal(item?.enabled, false);
  item?.click?.({} as never, {} as never, {} as never);
  assert.deepEqual(commands, []);
});
