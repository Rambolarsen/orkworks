import test from "node:test";
import assert from "node:assert/strict";

import { DEFAULT_SETTINGS } from "../electron/settingsMemory.ts";
import { buildMenuTemplate, findMenuItem } from "../electron/menuTemplate.ts";

test("menu template uses accelerators from settings", () => {
  const template = buildMenuTemplate({
    openExternal: () => {},
    appName: "OrkWorks",
    platform: "darwin",
    settings: {
      version: 1,
      hotkeys: {
        ...DEFAULT_SETTINGS.hotkeys,
        newSession: "CmdOrCtrl+Alt+N",
        toggleTerminalPanel: "CmdOrCtrl+Alt+T",
        resetLayout: "CmdOrCtrl+Alt+Backspace",
      },
    },
    sendCommand: () => {},
  });

  assert.equal(findMenuItem(template, "new-session")?.accelerator, "CmdOrCtrl+Alt+N");
  assert.equal(findMenuItem(template, "terminal")?.accelerator, "CmdOrCtrl+Alt+T");
  assert.equal(findMenuItem(template, "reset-layout")?.accelerator, "CmdOrCtrl+Alt+Backspace");
});

test("shell menu entries keep their existing identities and act as destinations instead of panel checkboxes", () => {
  const template = buildMenuTemplate({
    openExternal: () => {},
    appName: "OrkWorks",
    platform: "darwin",
    settings: DEFAULT_SETTINGS,
    sendCommand: () => {},
  });

  assert.equal(findMenuItem(template, "capacity"), undefined);
  for (const id of ["sessions", "detail", "terminal", "recommendations"]) {
    const item = findMenuItem(template, id);
    assert.ok(item, `${id} remains available`);
    assert.notEqual(item.type, "checkbox");
    assert.equal(item.id, id);
  }
});

test("menu template omits optional reset layout accelerator when unset", () => {
  const template = buildMenuTemplate({
    openExternal: () => {},
    appName: "OrkWorks",
    platform: "darwin",
    settings: DEFAULT_SETTINGS,
    sendCommand: () => {},
  });

  assert.equal(findMenuItem(template, "reset-layout")?.accelerator, undefined);
});

test("menu command handlers are suppressible during hotkey capture", () => {
  const commands: Array<{ action: string; panelId?: string }> = [];
  const template = buildMenuTemplate({
    openExternal: () => {},
    appName: "OrkWorks",
    platform: "linux",
    settings: DEFAULT_SETTINGS,
    isHotkeyCaptureActive: () => true,
    sendCommand: (command) => commands.push(command),
  });

  findMenuItem(template, "new-session")?.click?.({} as never, {} as never, {} as never);
  findMenuItem(template, "sessions")?.click?.({} as never, {} as never, {} as never);

  assert.deepEqual(commands, []);
});

test("menu template removes accelerators and native roles during hotkey capture", () => {
  const template = buildMenuTemplate({
    openExternal: () => {},
    appName: "OrkWorks",
    platform: "darwin",
    settings: {
      version: 1,
      hotkeys: {
        ...DEFAULT_SETTINGS.hotkeys,
        resetLayout: "CmdOrCtrl+Alt+Backspace",
      },
    },
    isHotkeyCaptureActive: () => true,
    sendCommand: () => {},
  });

  assert.equal(findMenuItem(template, "new-session")?.accelerator, undefined);
  assert.equal(findMenuItem(template, "sessions")?.accelerator, undefined);
  assert.equal(findMenuItem(template, "reset-layout")?.accelerator, undefined);
  assert.equal(findMenuItem(template, "sessions")?.enabled, false);
  assert.equal(findMenuItem(template, "detail")?.enabled, false);

  const serializedTemplate = JSON.stringify(template);
  assert.equal(serializedTemplate.includes('"role"'), false);
});


test("Review menu routes to the validated shell destination without adding an accelerator", () => {
  const commands: Array<{ action: string; panelId?: string }> = [];
  const template = buildMenuTemplate({ appName: "OrkWorks", platform: "darwin", settings: DEFAULT_SETTINGS, openExternal: () => {},
    sendCommand: command => commands.push(command) });
  const review = findMenuItem(template, "review");
  assert.ok(review);
  assert.equal(review.accelerator, undefined);
  review.click?.({} as never, {} as never, {} as never);
  assert.deepEqual(commands, [{ action: "focus", panelId: "review" }]);
});

for (const capturing of [false, true]) {
  test(`Learn More opens the public site only outside hotkey capture (${capturing})`, () => {
    const opened: string[] = [];
    const commands: unknown[] = [];
    const template = buildMenuTemplate({ appName: "OrkWorks", platform: "darwin", settings: DEFAULT_SETTINGS,
      isHotkeyCaptureActive: () => capturing, openExternal: url => opened.push(url),
      sendCommand: command => commands.push(command) });
    const help = template.find(item => item.role === "help" || item.label === "Help");
    const learnMore = (help?.submenu as Array<{ label?: string; click?: (...args: unknown[]) => void }>).find(item => item.label === "Learn More");
    assert.ok(learnMore);
    learnMore.click?.();
    assert.deepEqual(opened, capturing ? [] : ["https://rambolarsen.github.io/orkworks/"]);
    assert.deepEqual(commands, []);
  });
}


test("Jump to Session uses its saved shortcut and suppresses commands during capture", () => {
  const commands: unknown[] = [];
  const build = (capturing: boolean) => buildMenuTemplate({ appName: "OrkWorks", platform: "darwin",
    settings: { ...DEFAULT_SETTINGS, hotkeys: { ...DEFAULT_SETTINGS.hotkeys, jumpToSession: "CmdOrCtrl+Alt+P" } },
    openExternal: () => {}, isHotkeyCaptureActive: () => capturing, sendCommand: command => commands.push(command) });
  const item = findMenuItem(build(false), "jump-to-session");
  assert.equal(item?.accelerator, "CmdOrCtrl+Alt+P");
  item?.click?.({} as never, {} as never, {} as never);
  assert.deepEqual(commands, [{ action: "jump-to-session" }]);
  const captured = findMenuItem(build(true), "jump-to-session");
  assert.equal(captured?.accelerator, undefined);
  captured?.click?.({} as never, {} as never, {} as never);
  assert.equal(commands.length, 1);
});

test("Review, Changes, Actions, Next Action, and Jump to Next Attention Session use saved shortcuts and suppress during capture", () => {
  const commands: unknown[] = [];
  const customHotkeys = {
    ...DEFAULT_SETTINGS.hotkeys,
    openReview: "CmdOrCtrl+Shift+V",
    openChanges: "CmdOrCtrl+Shift+G",
    toggleActionsPanel: "CmdOrCtrl+Shift+A",
    nextAction: "CmdOrCtrl+Shift+N",
    jumpToNextAttentionSession: "CmdOrCtrl+Alt+J",
  };
  const build = (capturing: boolean) => buildMenuTemplate({
    appName: "OrkWorks",
    platform: "darwin",
    settings: { ...DEFAULT_SETTINGS, hotkeys: customHotkeys },
    openExternal: () => {},
    isHotkeyCaptureActive: () => capturing,
    sendCommand: (command) => commands.push(command),
  });

  const active = build(false);
  const expectations: Array<[string, string, unknown]> = [
    ["review", "CmdOrCtrl+Shift+V", { action: "focus", panelId: "review" }],
    ["changes", "CmdOrCtrl+Shift+G", { action: "focus", panelId: "changes" }],
    ["actions", "CmdOrCtrl+Shift+A", { action: "focus", panelId: "actions" }],
    ["next-action", "CmdOrCtrl+Shift+N", { action: "focus", panelId: "next-action" }],
    ["jump-to-next-attention-session", "CmdOrCtrl+Alt+J", { action: "jump-to-next-attention-session" }],
  ];
  for (const [id, accelerator, expectedCommand] of expectations) {
    const item = findMenuItem(active, id);
    assert.ok(item, `${id} menu item exists`);
    assert.equal(item.accelerator, accelerator);
    item.click?.({} as never, {} as never, {} as never);
    assert.deepEqual(commands.at(-1), expectedCommand);
  }

  const captured = build(true);
  const countBefore = commands.length;
  for (const [id] of expectations) {
    const item = findMenuItem(captured, id);
    assert.equal(item?.accelerator, undefined);
    assert.equal(item?.enabled, false);
    item?.click?.({} as never, {} as never, {} as never);
  }
  assert.equal(commands.length, countBefore);
});
