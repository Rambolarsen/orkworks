import test from "node:test";
import assert from "node:assert/strict";
import {
  parseTerminalControlMessage,
  shouldReplayTerminalOutputOnClose,
  appendPendingInput,
  canSendTerminalInput,
} from "../src/terminalProtocol.ts";

test("parseTerminalControlMessage parses typed ended frames", () => {
  assert.deepEqual(
    parseTerminalControlMessage('{"type":"ended","status":"killed"}'),
    { type: "ended", status: "killed" },
  );
});

test("replay-start accepts only closed terminal color modes", () => {
  const frame = { type: "replay-start", cursor: 0 };
  for (const terminalColorMode of ["dark", "light"]) {
    const qualified = { ...frame, terminalColorMode };
    assert.deepEqual(parseTerminalControlMessage(JSON.stringify(qualified)), qualified);
  }
  for (const terminalColorMode of [undefined, "auto", 1, null]) {
    assert.deepEqual(parseTerminalControlMessage(JSON.stringify({ ...frame, terminalColorMode })), frame);
  }
});

test("managed replay requires a supported palette and a valid bound mode", () => {
  const frame = { type: "replay-start", cursor: 0, terminalColorMode: "light" };
  const managed = { ...frame, terminalColorReplyPalette: "phosphor-v1" };
  assert.deepEqual(parseTerminalControlMessage(JSON.stringify(managed)), managed);
  for (const invalid of [
    { terminalColorReplyPalette: "phosphor-v2" },
    { terminalColorReplyPalette: null },
    { terminalColorMode: "auto" },
    { cursor: -1 },
  ]) {
    assert.deepEqual(parseTerminalControlMessage(JSON.stringify({ ...managed, ...invalid })), {
      type: "terminal-incompatible-color-reply",
    });
  }
});

test("parseTerminalControlMessage parses typed error frames", () => {
  assert.deepEqual(
    parseTerminalControlMessage('{"type":"error","code":"pty_wait_failed","message":"boom"}'),
    { type: "error", code: "pty_wait_failed", message: "boom" },
  );
});

test("parseTerminalControlMessage ignores malformed payloads", () => {
  assert.equal(parseTerminalControlMessage("not json"), null);
  assert.equal(parseTerminalControlMessage('{"type":"ended"}'), null);
});

test("parseTerminalControlMessage parses typed input-dropped frames", () => {
  assert.deepEqual(
    parseTerminalControlMessage('{"type":"input-dropped"}'),
    { type: "input-dropped" },
  );
});

test("terminal-output-gap accepts a missing range and bounded checkpoint", () => {
  const gap = { type: "terminal-output-gap", fromCursor: 0, toCursor: 2, checkpoint: [0, 27, 255] };
  assert.deepEqual(parseTerminalControlMessage(JSON.stringify(gap)), gap);

  for (const invalid of [
    { fromCursor: -1 }, { fromCursor: 0.5 }, { fromCursor: "0" },
    { toCursor: 0 }, { toCursor: Number.MAX_SAFE_INTEGER + 1 },
    { checkpoint: null }, { checkpoint: "bytes" }, { checkpoint: [-1] },
    { checkpoint: [256] }, { checkpoint: [0.5] }, { checkpoint: ["0"] },
    { checkpoint: Array(513).fill(0) },
  ]) {
    assert.equal(parseTerminalControlMessage(JSON.stringify({ ...gap, ...invalid })), null);
  }
});

test("shouldReplayTerminalOutputOnClose skips intentional detach", () => {
  assert.equal(
    shouldReplayTerminalOutputOnClose({ disposed: true, receivedData: false }),
    false,
  );
  assert.equal(
    shouldReplayTerminalOutputOnClose({ disposed: false, receivedData: false }),
    true,
  );
  assert.equal(
    shouldReplayTerminalOutputOnClose({ disposed: false, receivedData: true }),
    false,
  );
});

test("appendPendingInput appends while under the cap", () => {
  assert.deepEqual(appendPendingInput("abc", "def", 10), {
    next: "abcdef",
    dropped: false,
  });
});

test("appendPendingInput accepts a chunk that exactly fills the cap", () => {
  assert.deepEqual(appendPendingInput("abcde", "fghij", 10), {
    next: "abcdefghij",
    dropped: false,
  });
});

test("appendPendingInput drops the incoming chunk once it would exceed the cap", () => {
  assert.deepEqual(appendPendingInput("abcdefghij", "k", 10), {
    next: "abcdefghij",
    dropped: true,
  });
});

test("appendPendingInput keeps reporting dropped on repeated overflow without growing", () => {
  const first = appendPendingInput("abcdefghij", "k", 10);
  const second = appendPendingInput(first.next, "lmno", 10);
  assert.deepEqual(second, { next: "abcdefghij", dropped: true });
});

test("canSendTerminalInput keeps the browser WebSocket buffer within the cap", () => {
  assert.equal(canSendTerminalInput(4, 6, 10), true);
  assert.equal(canSendTerminalInput(4, 7, 10), false);
});
