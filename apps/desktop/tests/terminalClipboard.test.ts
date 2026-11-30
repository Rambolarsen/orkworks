import test from "node:test";
import assert from "node:assert/strict";

import {
  classifyTerminalKeyEvent,
  copyTerminalSelection,
  installTerminalKeyHandler,
  installTerminalMouseGuards,
  isMacPlatform,
  pasteIntoTerminal,
  type TerminalKeyEventLike,
  type TerminalMouseGuardTarget,
} from "../src/terminalClipboard.ts";

function keyEvent(overrides: Partial<TerminalKeyEventLike> = {}): TerminalKeyEventLike {
  return {
    type: "keydown",
    key: "c",
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    preventDefault() {},
    ...overrides,
  };
}

test("isMacPlatform distinguishes darwin/macOS from Windows and Linux", () => {
  assert.equal(isMacPlatform("darwin"), true);
  assert.equal(isMacPlatform("MacIntel"), true);
  assert.equal(isMacPlatform("win32"), false);
  assert.equal(isMacPlatform("Win32"), false);
  assert.equal(isMacPlatform("linux"), false);
});

test("Windows/Linux Ctrl+Shift+C copies active selection and never passes through to PTY", () => {
  const evt = keyEvent({ ctrlKey: true, shiftKey: true, key: "C" });
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: true, canPaste: true }),
    { kind: "copy", clearSelection: false },
  );
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: false, canPaste: true }),
    { kind: "suppress", preventDefault: true },
  );
});

test("Windows/Linux Ctrl+C copies and clears selection when text is selected, otherwise sends SIGINT", () => {
  const evt = keyEvent({ ctrlKey: true, key: "c" });
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: true, canPaste: true }),
    { kind: "copy", clearSelection: true },
  );
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: false, canPaste: true }),
    { kind: "passthrough" },
  );
});

test("Windows/Linux Ctrl+Shift+V pastes only when terminal accepts input and never leaks bytes", () => {
  const evt = keyEvent({ ctrlKey: true, shiftKey: true, key: "V" });
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: false, canPaste: true }),
    { kind: "paste" },
  );
  assert.deepEqual(
    classifyTerminalKeyEvent(evt, { isMac: false, hasSelection: false, canPaste: false }),
    { kind: "suppress", preventDefault: true },
  );
});

test("macOS preserves Ctrl+C as SIGINT even with selection and leaves Cmd+C to native copy", () => {
  const ctrlC = keyEvent({ ctrlKey: true, key: "c" });
  assert.deepEqual(
    classifyTerminalKeyEvent(ctrlC, { isMac: true, hasSelection: true, canPaste: true }),
    { kind: "passthrough" },
  );
  assert.deepEqual(
    classifyTerminalKeyEvent(ctrlC, { isMac: true, hasSelection: false, canPaste: true }),
    { kind: "passthrough" },
  );
  const cmdC = keyEvent({ metaKey: true, key: "c" });
  assert.deepEqual(
    classifyTerminalKeyEvent(cmdC, { isMac: true, hasSelection: true, canPaste: true }),
    { kind: "passthrough" },
  );
});

test("existing app shell shortcuts stay suppressed on all platforms", () => {
  for (const isMac of [false, true]) {
    const mod = isMac ? { metaKey: true } : { ctrlKey: true };
    assert.deepEqual(
      classifyTerminalKeyEvent(keyEvent({ ...mod, shiftKey: true, key: "S" }), {
        isMac,
        hasSelection: false,
        canPaste: true,
      }),
      { kind: "suppress", preventDefault: false },
    );
    assert.deepEqual(
      classifyTerminalKeyEvent(keyEvent({ ...mod, key: "n" }), {
        isMac,
        hasSelection: false,
        canPaste: true,
      }),
      { kind: "suppress", preventDefault: false },
    );
  }
});

test("Alt and Meta combinations keep copy and paste in shell shortcut handling", () => {
  const context = { isMac: false, hasSelection: true, canPaste: true };
  for (const modifier of [{ altKey: true }, { metaKey: true }]) {
    for (const key of ["c", "v"]) {
      const event = keyEvent({ ...modifier, ctrlKey: true, key });
      assert.deepEqual(classifyTerminalKeyEvent(event, context), { kind: "passthrough" });
      assert.deepEqual(
        classifyTerminalKeyEvent({ ...event, shiftKey: true }, context),
        { kind: "suppress", preventDefault: false },
      );
    }
  }
});

test("non-keydown events pass through without duplicating copy or paste", () => {
  const keyup = keyEvent({ type: "keyup", ctrlKey: true, shiftKey: true, key: "C" });
  assert.deepEqual(
    classifyTerminalKeyEvent(keyup, { isMac: false, hasSelection: true, canPaste: true }),
    { kind: "passthrough" },
  );
});

test("installTerminalKeyHandler executes copy, clears selection only on Ctrl+C, and falls back when navigator clipboard fails", async () => {
  let selection = "hello world";
  let cleared = 0;
  let focused = 0;
  const pasted: string[] = [];
  const written: string[] = [];
  let handler: ((e: TerminalKeyEventLike) => boolean) | null = null;

  installTerminalKeyHandler(
    {
      attachCustomKeyEventHandler(fn) {
        handler = fn;
      },
      hasSelection: () => selection.length > 0,
      getSelection: () => selection,
      clearSelection: () => {
        cleared += 1;
        selection = "";
      },
      focus: () => {
        focused += 1;
      },
      paste: (text) => {
        pasted.push(text);
      },
    },
    {
      getPlatform: () => "win32",
      canPaste: () => true,
      writeClipboard: async (text) => {
        written.push(text);
      },
      readClipboard: async () => "pasted text",
    },
  );

  assert.ok(handler);
  let prevented = 0;
  // Ctrl+Shift+C copies without clearing selection and suppresses PTY key.
  assert.equal(
    handler!(
      keyEvent({
        ctrlKey: true,
        shiftKey: true,
        key: "C",
        preventDefault: () => {
          prevented += 1;
        },
      }),
    ),
    false,
  );
  assert.equal(prevented, 1);
  assert.deepEqual(written, ["hello world"]);
  assert.equal(cleared, 0);

  // Ctrl+C with selection copies and clears selection so a second Ctrl+C sends SIGINT.
  assert.equal(
    handler!(
      keyEvent({
        ctrlKey: true,
        key: "c",
        preventDefault: () => {
          prevented += 1;
        },
      }),
    ),
    false,
  );
  assert.equal(prevented, 2);
  assert.deepEqual(written, ["hello world", "hello world"]);
  assert.equal(cleared, 1);

  // Second Ctrl+C now passes through to send SIGINT.
  assert.equal(handler!(keyEvent({ ctrlKey: true, key: "c" })), true);

  // Ctrl+Shift+V pastes clipboard text via term.paste().
  assert.equal(
    handler!(
      keyEvent({
        ctrlKey: true,
        shiftKey: true,
        key: "V",
        preventDefault: () => {
          prevented += 1;
        },
      }),
    ),
    false,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(focused, 1);
  assert.deepEqual(pasted, ["pasted text"]);
});

test("copyTerminalSelection falls back to secondary clipboard writer when primary rejects", async () => {
  const fallbackWrites: string[] = [];
  const copied = copyTerminalSelection(
    {
      hasSelection: () => true,
      getSelection: () => "fallback text",
    },
    async () => {
      throw new Error("clipboard denied");
    },
    async (text) => {
      fallbackWrites.push(text);
    },
  );
  assert.equal(copied, true);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(fallbackWrites, ["fallback text"]);
});

test("pasteIntoTerminal re-checks canPaste after async clipboard read and prefers native paste when provided", async () => {
  let writable = true;
  const pasted: string[] = [];
  let resolveRead: ((text: string) => void) | null = null;

  const pending = pasteIntoTerminal(
    {
      focus() {},
      paste: (text) => pasted.push(text),
    },
    {
      canPaste: () => writable,
      readClipboard: () => new Promise<string>((resolve) => { resolveRead = resolve; }),
    },
  );
  // Session ended while clipboard read was in flight: must not paste!
  writable = false;
  resolveRead!("late text");
  await pending;
  assert.deepEqual(pasted, []);

  // Native Electron paste triggers without reading raw clipboard text.
  writable = true;
  let nativeCalls = 0;
  let readCalls = 0;
  await pasteIntoTerminal(
    {
      focus() {},
      paste: (text) => pasted.push(text),
    },
    {
      canPaste: () => writable,
      triggerNativePaste: async () => {
        nativeCalls += 1;
      },
      readClipboard: async () => {
        readCalls += 1;
        return "unused";
      },
    },
  );
  assert.equal(nativeCalls, 1);
  assert.equal(readCalls, 0);
  assert.deepEqual(pasted, []);
});

test("installTerminalMouseGuards blocks right-click mousedown propagation, fixes non-macOS Shift-drag when mouse tracking is off, and preserves selections under ?1003h hover", () => {
  const listeners = new Map<string, (event: unknown) => void>();
  const removed = new Set<string>();
  const host: TerminalMouseGuardTarget = {
    addEventListener(type, listener, capture) {
      assert.ok(type === "mousedown" || type === "mousemove");
      assert.equal(capture, true);
      listeners.set(type, listener as (event: unknown) => void);
    },
    removeEventListener(type, listener, capture) {
      assert.ok(type === "mousedown" || type === "mousemove");
      assert.equal(capture, true);
      if (listeners.get(type) === listener) removed.add(type);
    },
  };

  let mouseTrackingMode: "none" | "vt200" | "any" = "vt200";
  let hasSelection = false;
  const dispatched: Array<{ shiftKey: boolean; button: number }> = [];
  const dispose = installTerminalMouseGuards(
    host,
    {
      modes: {
        get mouseTrackingMode() {
          return mouseTrackingMode;
        },
      },
      hasSelection: () => hasSelection,
    },
    {
      getPlatform: () => "win32",
      createSyntheticMouseDown: (init) => ({ ...init, button: init.button ?? 0, shiftKey: Boolean(init.shiftKey) }),
    },
  );

  const captureListener = listeners.get("mousedown");
  const moveListener = listeners.get("mousemove");
  assert.ok(captureListener);
  assert.ok(moveListener);

  // 1. Right-click while mouse tracking is active stops propagation so xterm sends zero mouse bytes.
  let rightStopped = 0;
  captureListener!({
    button: 2,
    shiftKey: false,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    stopPropagation() {
      rightStopped += 1;
    },
    stopImmediatePropagation() {},
    preventDefault() {},
    target: null,
  });
  assert.equal(rightStopped, 1);

  // 2. Shift-drag while mouse tracking IS active passes through to xterm's native shouldForceSelection.
  let shiftActiveStopped = 0;
  captureListener!({
    button: 0,
    shiftKey: true,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    clientX: 20,
    clientY: 30,
    buttons: 1,
    detail: 1,
    stopPropagation() {
      shiftActiveStopped += 1;
    },
    stopImmediatePropagation() {
      shiftActiveStopped += 1;
    },
    preventDefault() {},
    target: {
      dispatchEvent(evt: { shiftKey: boolean; button: number }) {
        dispatched.push(evt);
        return true;
      },
    },
  });
  assert.equal(shiftActiveStopped, 0);
  assert.deepEqual(dispatched, []);

  // 3. Shift-drag when mouse tracking is OFF and there is no selection redispatches with shiftKey=false.
  mouseTrackingMode = "none";
  hasSelection = false;
  let shiftOffStopped = 0;
  let shiftOffPrevented = 0;
  captureListener!({
    button: 0,
    shiftKey: true,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    clientX: 20,
    clientY: 30,
    buttons: 1,
    detail: 1,
    stopPropagation() {
      shiftOffStopped += 1;
    },
    stopImmediatePropagation() {
      shiftOffStopped += 1;
    },
    preventDefault() {
      shiftOffPrevented += 1;
    },
    target: {
      dispatchEvent(evt: { shiftKey: boolean; button: number }) {
        dispatched.push(evt);
        return true;
      },
    },
  });
  assert.equal(shiftOffStopped, 1);
  assert.equal(shiftOffPrevented, 1);
  assert.equal(dispatched.length, 1);
  assert.equal(dispatched[0].shiftKey, false);
  assert.equal(dispatched[0].button, 0);

  // 4. Shift-click when a selection ALREADY exists stays untouched (incremental extend).
  hasSelection = true;
  let extendStopped = 0;
  captureListener!({
    button: 0,
    shiftKey: true,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    clientX: 40,
    clientY: 50,
    buttons: 1,
    detail: 1,
    stopPropagation() {
      extendStopped += 1;
    },
    stopImmediatePropagation() {
      extendStopped += 1;
    },
    preventDefault() {},
    target: {
      dispatchEvent(evt: { shiftKey: boolean; button: number }) {
        dispatched.push(evt);
        return true;
      },
    },
  });
  assert.equal(extendStopped, 0);
  assert.equal(dispatched.length, 1);

  // 5. Under ?1003h ("any") mouse tracking, hover-only mousemove (buttons === 0) is stopped only while selected.
  const fireMove = (buttons: number) => {
    let stopped = 0;
    moveListener!({
      buttons,
      stopPropagation() {
        stopped += 1;
      },
    });
    return stopped;
  };
  mouseTrackingMode = "any";
  hasSelection = true;
  assert.equal(fireMove(0), 1, "hover mousemove must stop while selected under ?1003h");
  assert.equal(fireMove(1), 0, "active drag mousemove must still pass through while selected");
  hasSelection = false;
  assert.equal(fireMove(0), 0, "hover mousemove must resume once selection is cleared");
  mouseTrackingMode = "vt200";
  hasSelection = true;
  assert.equal(fireMove(0), 0, "non-any mouse tracking modes do not suppress hover mousemove");

  dispose();
  assert.equal(removed.has("mousedown"), true);
  assert.equal(removed.has("mousemove"), true);
});
