import { promptRowState, promptPlacement } from "../src/promptPlacement.ts";
import { createRequire } from "node:module";
import type { Terminal } from "@xterm/xterm";

import assert from "node:assert/strict";
import test from "node:test";
import { PromptReadiness, dismissForData, nextPrompt, validDraft, PromptDismissals } from "../src/nextPrompt.ts";
import type { SessionInfo } from "../src/api.ts";

const suggestion = {
  prompt: "Rerun the delayed refresh test.", kind: "verify" as const, reason: "Refresh changed.",
  confidence: 0.9, turn: "launch:3", revision: "42", outputCursor: 0, observedAt: "2026-12-22T10:01:00Z",
};
const session = {
  id: "a", lifecycle: "alive", memoryState: "live", connectivity: "online",
  attention: "idle", observedStatus: "done", attentionOrigin: "harness_hook",
  attentionSource: "agent", attentionUpdatedAt: suggestion.observedAt, promptSuggestion: suggestion,
} as SessionInfo;

test("only a current native completion can offer a follow-up", () => {
  assert.equal(nextPrompt(session)?.prompt, suggestion.prompt);
  for (const change of [
    { attention: "working" }, { attention: "needs_you" }, { attentionReason: "approval" },
    { attentionOrigin: "peon" }, { observedStatus: "stale" }, { connectivity: "offline" },
    { lifecycle: "dead" }, { atUsageLimit: true }, { needsUserInput: true },
    { attentionUpdatedAt: "later" }, { promptSuggestion: undefined, nextAction: "stale" },
  ]) assert.equal(nextPrompt({ ...session, ...change } as SessionInfo), null);
});

test("invalid output and unsafe edits are rejected", () => {
  for (const prompt of [" ", "one\ntwo", "a\u001bb", "a\u2028b", "\u202eabc", "x".repeat(241)]) {
    assert.equal(validDraft(prompt), false);
  }
  assert.ok(validDraft("😀".repeat(240)));
  for (const confidence of [NaN, 0.79, 1.1]) {
    assert.equal(nextPrompt({ ...session, promptSuggestion: { ...suggestion, confidence } }), null);
  }
});

test("dismissals survive refocus but stay scoped to workspace, session and turn", () => {
  const dismissed = new PromptDismissals();
  dismissed.hide("w", "a", suggestion.turn);
  dismissed.hide("w", "a", "launch:5");
  assert.ok(dismissed.has("w", "a", suggestion.turn));
  assert.ok(!dismissed.has("other", "a", suggestion.turn));
  assert.ok(!dismissed.has("w", "b", suggestion.turn));
  assert.ok(!dismissed.has("w", "a", "launch:4"));
});

test("terminal focus reports preserve suggestions, actual input dismisses them", () => {
  assert.equal(dismissForData("\x1b[I"), false);
  assert.equal(dismissForData("\x1b[O"), false);
  assert.equal(dismissForData("x"), true);
  assert.equal(dismissForData("\x1b[Itext"), true);
  assert.equal(dismissForData("\r"), true);
});

test("replay, disconnect and input before the first suggestion block delivery", () => {
  const gate = new PromptReadiness();
  const now = Date.parse(suggestion.observedAt);
  assert.equal(gate.allows(suggestion.observedAt), false);
  gate.finishReplay({ write: (_, done) => done?.() }, () => {});
  gate.input("\x1b[O", now);
  gate.input("\x1b[I", now);
  assert.ok(gate.allows(suggestion.observedAt));
  gate.input("p", now);
  assert.equal(gate.allows(suggestion.observedAt), false);
  assert.equal(gate.allows(new Date(now - 1).toISOString()), false);
  assert.equal(gate.allows("bad"), false);
  assert.ok(gate.allows(new Date(now + 100).toISOString()));
  gate.pause();
  assert.equal(gate.allows(new Date(now + 100).toISOString()), false);
});

function promptFixture() {
  const occupied = new Map<number, string>();
  const line = {
    isWrapped: false,
    getCell: (i: number) => ({
      getChars: () => occupied.get(i) ?? "",
      getWidth: () => 1,
      isAttributeDefault: () => !occupied.has(i),
    }),
  };
  const buffer = {
    type: "normal", baseY: 4, viewportY: 4, cursorY: 1, cursorX: 2,
    getLine: (i: number) => i === 5 ? line : undefined,
  };
  const cursor = { isCursorHidden: false, isCursorInitialized: true };
  const terminal = {
    cols: 80, rows: 24, buffer: { active: buffer }, hasSelection: () => false,
    _core: { coreService: cursor },
  };
  return { terminal, cursor, buffer, line, occupied, read: () => promptPlacement(terminal as unknown as Terminal) };
}

test("one compact row stays outside the grid for empty, occupied, wrapped and narrow prompts", () => {
  const f = promptFixture();
  f.occupied.set(0, "❯");
  assert.equal(f.read(), "below");
  for (const [at, char] of [[2, "a"], [79, "x"], [42, ""]] as const) {
    f.occupied.set(at, char);
    assert.equal(f.read(), "below");
    f.occupied.delete(at);
  }
  f.line.isWrapped = true;
  assert.equal(f.read(), "below");
  f.line.isWrapped = false;
  f.buffer.cursorX = 74;
  assert.equal(f.read(), "below");
});

test("scrollback, selection, alternate buffers and unavailable cursor state suppress the prompt", () => {
  for (const change of [
    { viewportY: 0 }, { type: "alternate" }, { cursorY: 24 },
  ]) {
    const f = promptFixture();
    Object.assign(f.buffer, change);
    assert.equal(f.read(), null);
  }
  const f = promptFixture();
  f.cursor.isCursorHidden = true;
  assert.equal(f.read(), null);
  f.cursor.isCursorHidden = false;
  f.terminal.hasSelection = () => true;
  assert.equal(f.read(), null);
  f.terminal.hasSelection = () => false;
  Reflect.deleteProperty(f.terminal, "_core");
  assert.equal(f.read(), null);
});

test("the installed xterm parser exposes cursor visibility and native completion cells", async () => {
  const { Terminal } = createRequire(import.meta.url)("@xterm/xterm") as typeof import("@xterm/xterm");
  const terminal = new Terminal({ cols: 40, rows: 4 });
  const write = (text: string) => new Promise<void>(resolve => terminal.write(text, resolve));
  try {
    // No DOM focus event initializes the cursor in this Node test.
    const core = (terminal as unknown as { _core: { coreService: { isCursorInitialized: boolean } } })._core;
    core.coreService.isCursorInitialized = true;
    await write("❯ ");
    assert.equal(promptPlacement(terminal), "below");
    await write("\x1b[90mNative\x1b[0m\x1b[6D");
    assert.equal(promptPlacement(terminal), "below");
    await write("\x1b[K\x1b[?25l");
    assert.equal(promptPlacement(terminal), null);
    await write("\x1b[?25h");
    assert.equal(promptPlacement(terminal), "below");
    await write("\x1b[?1049h\r› Ask Codex to do anything\x1b[3G");
    assert.equal(promptPlacement(terminal), null);
    assert.equal(promptPlacement(terminal, "other"), null);
    assert.equal(promptPlacement(terminal, "codex"), "below");
    await write("\x1b[2K");
    assert.equal(promptPlacement(terminal, "codex"), "below");
    await write("\x1b[?25l");
    assert.equal(promptPlacement(terminal, "codex"), null);
  } finally {
    terminal.dispose();
  }
});

test("live OSC status revokes an old draft before the session refresh", async () => {
  const { Terminal } = createRequire(import.meta.url)("@xterm/xterm") as typeof import("@xterm/xterm");
  const terminal = new Terminal({ cols: 40, rows: 4 });
  const write = (text: string) => new Promise<void>(resolve => terminal.write(text, resolve));
  const gate = new PromptReadiness();
  const sub = gate.watchStatus(terminal, () => {});
  const frame = (text: string) => {
    gate.writeFrame(terminal, new TextEncoder().encode(text), () => {});
    return write("");
  };
  try {
    const stamp = "2026-12-22T10:00:00Z";
    const next = "2026-12-22T10:01:00Z";
    await write("\x1b]7501;state=working:app=codex\x07");
    await new Promise<void>(resolve => gate.finishReplay(terminal, resolve, 10));
    assert.equal(gate.allows(stamp, 10), true);
    const pending = [frame("\x1b]7501;state=work"), frame("ing:app=codex\x1b\\"), frame("\x1b]7501;state=done:app=codex\x07")];
    assert.equal(gate.allows(next, 13), false);
    await Promise.all(pending);
    assert.equal(gate.allows(next, 13), true);
    assert.equal(gate.allows(stamp, 10), false);
    // A delayed snapshot never previously presented must also be rejected.
    assert.equal(gate.allows("2026-12-22T10:00:30Z", 11), false);
    await frame("\x1b]7501;state=blocked:app=codex:kind=permission\x07");
    assert.equal(gate.allows(next, 13), false);
    gate.input("x", Date.parse("2026-12-22T10:03:00Z"));
    await frame("\x1b]7501;state=done:app=codex\x07");
    assert.equal(gate.allows("2026-12-22T10:02:00Z", 15), false);
  } finally {
    sub.dispose();
    terminal.dispose();
  }
});

test("missing cursor or a gap in terminal output fails closed", () => {
  for (const outputCursor of [undefined, -1, 0.5, Number.MAX_SAFE_INTEGER + 1]) {
    assert.equal(nextPrompt({ ...session, promptSuggestion: { ...suggestion, outputCursor } } as SessionInfo), null);
  }
  const gate = new PromptReadiness();
  const callbacks: Array<() => void> = [];
  const terminal = { write: (_: Uint8Array, done?: () => void) => callbacks.push(done!) };
  gate.finishReplay(terminal, () => {}, 3);
  callbacks.shift()!();
  assert.ok(gate.allows(suggestion.observedAt, 3));
  gate.gap(terminal, 9, new Uint8Array(), () => {});
  assert.equal(gate.allows(suggestion.observedAt, 3), false);
  assert.equal(gate.allows(suggestion.observedAt, 9), false);
  callbacks.shift()!();
  assert.ok(gate.allows(suggestion.observedAt, 9));
  assert.equal(gate.allows(suggestion.observedAt, 3), false);
});

test("only the current replay can enable prompts after the terminal parser drains", () => {
  const gate = new PromptReadiness();
  const queue: Array<() => void> = [];
  const terminal = {
    write(data: string | Uint8Array, callback?: () => void) {
      assert.equal(data.length, 0);
      queue.push(callback!);
    },
  };
  let notifications = 0;
  const end = () => gate.finishReplay(terminal, () => notifications++);
  end();
  assert.equal(gate.allows(suggestion.observedAt), false);
  gate.pause();
  end();
  queue.shift()!();
  assert.equal(gate.allows(suggestion.observedAt), false);
  assert.equal(notifications, 0);
  queue.shift()!();
  assert.equal(gate.allows(suggestion.observedAt), true);
  assert.equal(notifications, 1);
  gate.pause();
  end();
  gate.pause();
  queue.shift()!();
  assert.equal(gate.allows(suggestion.observedAt), false);
  assert.equal(notifications, 1);
});

test("replay readiness observes the final xterm cursor state", async () => {
  const { Terminal } = createRequire(import.meta.url)("@xterm/xterm") as typeof import("@xterm/xterm");
  const terminal = new Terminal({ cols: 40, rows: 4 });
  const gate = new PromptReadiness();
  try {
    terminal.write(new TextEncoder().encode("\x1b[?1049h\x1b[?25l"));
    const ready = new Promise<void>(resolve => gate.finishReplay(terminal, resolve));
    assert.equal(gate.allows(suggestion.observedAt), false);
    await ready;
    assert.equal(gate.allows(suggestion.observedAt), true);
    assert.equal(terminal.buffer.active.type, "alternate");
    assert.equal(promptPlacement(terminal, "codex"), null);
  } finally {
    terminal.dispose();
  }
});

test("Codex terminal completion requires a matching sidecar-confirmed done transition", () => {
  const native = {
    ...session, harnessId: "codex", observedStatus: "idle",
    attentionSource: "backend_inference", attentionOrigin: "codex_terminal",
    promptSuggestion: { ...suggestion, codexDone: true },
  } as SessionInfo;
  assert.equal(nextPrompt(native), native.promptSuggestion);
  for (const change of [
    { promptSuggestion: suggestion }, { harnessId: "other" }, { harnessId: undefined },
    { attentionSource: "peon" }, { attentionOrigin: "backend_inference" },
    { observedStatus: "working" }, { attentionReason: "approval" },
    { attentionUpdatedAt: "stale" }, { atUsageLimit: true },
  ]) assert.equal(nextPrompt({ ...native, ...change } as SessionInfo), null);
});

test("prompt coverage counts each completed turn once across polls and remounts", () => {
  const gate = new PromptReadiness();
  for (const stage of ["idle", "received", "displayed"] as const) {
    gate.countPrompt(suggestion.observedAt, stage);
    gate.countPrompt(suggestion.observedAt, stage);
  }
  gate.countPrompt("2026-12-22T10:02:00Z", "idle");
  assert.deepEqual(gate.promptCounts, { idle: 2, received: 1, displayed: 1 });
});

test("moving focus from xterm into the suggestion keeps the click target active", () => {
  const terminal = {} as Node, button = {} as Node, sidebar = {} as Node;
  const host = (child: Node) => ({ contains: (node: Node | null) => node === child }) as HTMLElement;
  const state = (node: Node | null, ready = true) => promptRowState(ready, host(terminal), host(button), node);
  assert.equal(state(sidebar), "tab-stop", "Tab must reach the edit button before xterm");
  assert.equal(state(button), "visible");
  assert.equal(state(terminal), "visible");
  assert.equal(state(null), "tab-stop");
  assert.equal(state(button, false), "hidden", "stale controls leave tab order");
});
