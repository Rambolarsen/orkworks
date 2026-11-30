import assert from "node:assert/strict";
import { setImmediate as nextTurn } from "node:timers/promises";
import test from "node:test";
import type { BrowserWindow } from "electron";
import { installWindowsApplicationMenu } from "../electron/windowChrome.ts";

function fixture(zoomFactor = 2) {
  let onMessage: ((command: Buffer, detail: Buffer) => void) | undefined;
  const state = { focused: true, destroyed: false, capturing: false };
  const calls: Array<{ x?: number; y?: number; callback?: () => void }> = [];
  const window = {
    hookWindowMessage(message: number, handler: typeof onMessage) {
      assert.equal(message, 0x0112);
      onMessage = handler;
    },
    isDestroyed: () => state.destroyed,
    isFocused: () => state.focused,
    webContents: { getZoomFactor: () => zoomFactor },
  };
  installWindowsApplicationMenu(
    window as unknown as BrowserWindow,
    () => ({ popup: (options = {}) => { calls.push(options); } }),
    () => state.capturing,
  );

  return {
    calls,
    state,
    send(command: number, detail = 0) {
      const wParam = Buffer.alloc(8);
      const lParam = Buffer.alloc(8);
      wParam.writeUInt32LE(command);
      lParam.writeUInt32LE(detail);
      assert.ok(onMessage);
      onMessage(wParam, lParam);
    },
  };
}

test("opens the application menu once beneath the zoomed title bar", async () => {
  const { send, calls } = fixture();
  send(0xf103);
  send(0xf100);
  assert.equal(calls.length, 0, "finish processing the Windows message first");
  await nextTurn();
  assert.equal(calls.length, 1);
  assert.deepEqual([calls[0].x, calls[0].y], [16, 76]);

  send(0xf100);
  await nextTurn();
  assert.equal(calls.length, 1, "never open two menus on the same window");
  calls[0].callback?.();

  send(0xf100);
  await nextTurn();
  assert.equal(calls.length, 2);
});

test("opens the application menu below the native title bar when zoomed out", async () => {
  const { send, calls } = fixture(0.5);
  send(0xf100);
  await nextTurn();
  assert.equal(calls[0]?.y, 38);
});

test("leaves the system menu, letter mnemonics, and window commands alone", async () => {
  const { send, calls } = fixture();
  send(0xf100, 0x20); // Alt+Space
  send(0xf100, 0x66); // Alt+F
  send(0xf000); // Resize
  await nextTurn();
  assert.equal(calls.length, 0);
});

test("ignores Alt during shortcut capture and rechecks focus before opening", async () => {
  const { send, calls, state } = fixture();
  state.capturing = true;
  send(0xf100);
  state.capturing = false;
  await nextTurn();
  assert.equal(calls.length, 0);

  send(0xf100);
  state.focused = false;
  await nextTurn();
  assert.equal(calls.length, 0);

  state.focused = true;
  send(0xf100);
  state.destroyed = true;
  await nextTurn();
  assert.equal(calls.length, 0);
});
