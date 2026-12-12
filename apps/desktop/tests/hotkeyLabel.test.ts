import test from "node:test";
import assert from "node:assert/strict";
import { formatHotkeyLabel } from "../src/hotkeyLabel.ts";

test("macOS labels put saved modifier aliases in native menu order", () => {
  assert.deepEqual(formatHotkeyLabel("CmdOrCtrl+Shift+S", "darwin"), {
    visible: "⇧⌘S", spoken: "Shift plus Command plus S",
  });
  assert.deepEqual(formatHotkeyLabel(" CommandOrControl + Left + Ctrl + Option ", "darwin"), {
    visible: "⌃⌥⌘←", spoken: "Control plus Option plus Command plus Left Arrow",
  });
  assert.deepEqual(formatHotkeyLabel("Meta+Return", "darwin"), {
    visible: "⌘↩", spoken: "Command plus Return",
  });
});

test("Windows and Linux use readable names for their modifiers", () => {
  assert.deepEqual(formatHotkeyLabel("CmdOrCtrl+Shift+S", "win32"), {
    visible: "Ctrl+Shift+S", spoken: "Control plus Shift plus S",
  });
  assert.equal(formatHotkeyLabel("Super+Enter", "win32").visible, "Win+Enter");
  assert.equal(formatHotkeyLabel("CommandOrControl+Meta+Right", "linux").visible, "Ctrl+Super+Right");
  assert.equal(formatHotkeyLabel("Control+Plus", "linux").visible, "Ctrl+Plus");
});

test("macOS navigation keys use menu symbols and readable names", () => {
  for (const [key, symbol, name] of [
    ["Home", "↖", "Home"],
    ["End", "↘", "End"],
    ["PageUp", "⇞", "Page Up"],
    ["PageDown", "⇟", "Page Down"],
  ]) {
    assert.deepEqual(formatHotkeyLabel(`Cmd+${key}`, "darwin"), {
      visible: `⌘${symbol}`, spoken: `Command plus ${name}`,
    });
  }
});

test("macOS Plus uses the shifted character as the menu key", () => {
  assert.deepEqual(formatHotkeyLabel("CmdOrCtrl+Shift+Plus", "darwin"), {
    visible: "⌘+", spoken: "Command plus Plus",
  });
});

test("function keys and invalid drafts remain inspectable", () => {
  assert.deepEqual(formatHotkeyLabel("F12", "darwin"), { visible: "F12", spoken: "F12" });
  assert.equal(formatHotkeyLabel("CmdOrCtrl++", "darwin").visible, "CmdOrCtrl++");
});
