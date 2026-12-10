import assert from "node:assert/strict";
import test from "node:test";
import { mkdtempSync, readFileSync, unlinkSync, rmdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createObserver, attachObserver, EVENT_TYPES, startDiagnostic } from "./copilot-live-status-observer.mjs";

const id = "synthetic-session";
const prompt = (type, requestId = "synthetic-private-request") => ({
  type, data: { requestId, question: "PRIVATE QUESTION", choices: ["PRIVATE CHOICE"] },
});

test("records allowlisted events and only matched request outcomes, never payloads or identifiers", () => {
  const rows = [];
  const observer = createObserver(id, row => rows.push(row));
  observer.observe({ type: "assistant.message", data: { content: "PRIVATE MESSAGE" } }, id);
  observer.observe({ type: "assistant.turn_start" }, id);
  observer.observe(prompt("user_input.requested"), id);
  observer.observe(prompt("user_input.completed"), id);
  observer.observe({ type: "session.idle", data: { aborted: false, content: "PRIVATE" } }, id);
  assert.deepEqual(rows.map(row => row.type), [
    "ready", "assistant.turn_start", "user_input.requested", "user_input.completed", "session.idle",
  ]);
  assert.equal(rows[2].correlation, "opened");
  assert.equal(rows[3].correlation, "matched");
  assert.equal(rows[4].pending, 0);
  assert.equal(rows[4].aborted, false);
  assert.doesNotMatch(JSON.stringify(rows), /PRIVATE|synthetic/);
});

test("matches request pairs by kind as well as ID; duplicate or unmatched completion stops", () => {
  for (const next of ["user_input.requested", "permission.completed"]) {
    const rows = [];
    const observer = createObserver(id, row => rows.push(row));
    observer.observe(prompt("user_input.requested"), id);
    observer.observe(prompt(next), id);
    assert.equal(rows.at(-1).type, "stopped");
    assert.equal(rows.at(-1).reason, next.endsWith("requested") ? "duplicate-request" : "unmatched-completion");
    observer.observe({ type: "session.idle" }, id);
    assert.equal(rows.length, 3);
  }
});

test("idle with a pending request is ambiguous, never reported as qualified idle", () => {
  const rows = [];
  const observer = createObserver(id, row => rows.push(row));
  observer.observe(prompt("elicitation.requested"), id);
  observer.observe({ type: "session.idle" }, id);
  assert.equal(rows.at(-1).reason, "idle-with-pending-request");
  assert.equal(rows.at(-1).type, "stopped");
});

test("stops on malformed request, replaced session, and shutdown", () => {
  for (const [event, sessionId, reason] of [
    [prompt("permission.requested", ""), id, "invalid-request-id"],
    [{ type: "assistant.turn_start" }, "different-session", "identity-changed"],
    [{ type: "assistant.turn_start", sessionId: "different-session" }, id, "identity-changed"],
    [{ type: "session.resume" }, id, "session-replaced"],
    [{ type: "session.shutdown" }, id, "session-ended"],
  ]) {
    const rows = [];
    createObserver(id, row => rows.push(row)).observe(event, sessionId);
    assert.deepEqual(rows.at(-1), { sequence: 1, type: "stopped", reason });
  }
});

test("limits retained rows and pending requests with one fixed stop receipt", () => {
  const rows = [];
  const observer = createObserver(id, row => rows.push(row));
  for (let i = 0; i < 200; i++) observer.observe({ type: "assistant.turn_start" }, id);
  assert.equal(rows.length, 130);
  assert.equal(rows.at(-1).reason, "event-limit");
  const requests = [];
  const other = createObserver(id, row => requests.push(row));
  for (let i = 0; i < 33; i++) other.observe(prompt("permission.requested", String(i)), id);
  assert.equal(requests.at(-1).reason, "pending-limit");
  assert.doesNotMatch(JSON.stringify(requests), /requestId/);
});

test("attaches only allowlisted event subscriptions and releases them on stop", () => {
  const subscriptions = new Map();
  const rows = [];
  const session = {
    sessionId: id,
    on(type, callback) {
      subscriptions.set(type, callback);
      return () => subscriptions.delete(type);
    },
  };
  const stop = attachObserver(session, row => rows.push(row));
  assert.deepEqual([...subscriptions.keys()], EVENT_TYPES);
  subscriptions.get("session.idle")({ type: "session.idle", data: { aborted: true } });
  assert.equal(rows.at(-1).aborted, true);
  stop("deadline");
  assert.equal(subscriptions.size, 0);
  assert.equal(rows.at(-1).reason, "deadline");
  stop("deadline");
  assert.equal(rows.length, 3);
});

test("missing identity fails closed without subscribing", () => {
  const rows = [];
  attachObserver({ on() { assert.fail("must not subscribe"); } }, row => rows.push(row));
  assert.deepEqual(rows, [{ sequence: 0, type: "stopped", reason: "invalid-session-id" }]);
});
test("subscription replay before readiness invalidates receipt and releases partial registrations", () => {
  const rows = [];
  let released = 0;
  attachObserver({ sessionId: id, on(type, callback) {
    callback({ type });
    return () => released++;
  } }, row => rows.push(row));
  assert.equal(rows.some(row => row.type === "ready"), false);
  assert.equal(rows.at(-1).reason, "subscription-race");
  assert.equal(released, 1);
});

test("receipt failure stops observing without throwing into CLI event dispatch", () => {
  const callbacks = new Map();
  const session = { sessionId: id, on(type, callback) {
    callbacks.set(type, callback);
    return () => callbacks.delete(type);
  } };
  attachObserver(session, row => {
    if (row.type !== "ready") throw new Error("private filesystem message");
  });
  assert.doesNotThrow(() => callbacks.get("assistant.turn_start")({ type: "assistant.turn_start" }));
  assert.equal(callbacks.size, 0);
});
test("diagnostic receipt opens exclusively, joins with no options and writes only safe rows", async () => {
  const dir = mkdtempSync(join(tmpdir(), "copilot-observer-"));
  try {
    const path = join(dir, "receipt.ndjson");
    const callbacks = new Map();
    let joins = 0;
    const stop = await startDiagnostic(async options => {
      joins++;
      assert.deepEqual(options, {});
      return { sessionId: id, on(type, callback) {
        callbacks.set(type, callback);
        return () => callbacks.delete(type);
      } };
    }, path);
    callbacks.get("user_input.requested")(prompt("user_input.requested"));
    callbacks.get("user_input.completed")(prompt("user_input.completed"));
    callbacks.get("session.idle")({ type: "session.idle" });
    stop("deadline");
    const text = readFileSync(path, "utf8");
    assert.doesNotMatch(text, /PRIVATE|synthetic/);
    assert.equal(JSON.parse(text.trim().split("\n").at(-1)).reason, "deadline");
    await startDiagnostic(async () => { joins++; }, path);
    assert.equal(joins, 1);
    assert.equal(readFileSync(path, "utf8"), text);
  } finally { try { unlinkSync(join(dir, "receipt.ndjson")); } finally { rmdirSync(dir); } }
});

test("join failure retains a fixed reason, no exception text or session data", async () => {
  const dir = mkdtempSync(join(tmpdir(), "copilot-observer-"));
  try {
    const path = join(dir, "receipt.ndjson");
    await startDiagnostic(async () => { throw new Error("private token/secret"); }, path);
    assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), {
      sequence: 0, type: "stopped", reason: "join-failed",
    });
  } finally { try { unlinkSync(join(dir, "receipt.ndjson")); } finally { rmdirSync(dir); } }
});
test("mismatched or missing callback event type stops without reporting idle", () => {
  for (const event of [{ type: "session.idle" }, {}]) {
    const rows = [];
    const callbacks = new Map();
    attachObserver({ sessionId: id, on(type, callback) {
      callbacks.set(type, callback);
      return () => callbacks.delete(type);
    } }, row => rows.push(row));
    callbacks.get("assistant.turn_start")(event);
    assert.equal(rows.at(-1).reason, "misrouted-event");
    assert.equal(callbacks.size, 0);
    assert.equal(rows.some(row => row.type === "session.idle"), false);
  }
});

test("join deadline settles promptly and ignores late native join resolution", async () => {
  const dir = mkdtempSync(join(tmpdir(), "copilot-observer-"));
  const path = join(dir, "receipt.ndjson");
  let resolveJoin;
  let subscribed = false;
  const joinResult = new Promise(resolve => { resolveJoin = resolve; });
  const qualification = startDiagnostic(() => joinResult, path, 10);
  let safeguard;
  try {
    const settled = await Promise.race([
      qualification.then(() => true),
      new Promise(resolve => { safeguard = setTimeout(() => resolve(false), 250); }),
    ]);
    assert.equal(settled, true);
    assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), {
      sequence: 0, type: "stopped", reason: "deadline",
    });
  } finally {
    clearTimeout(safeguard);
    resolveJoin({ sessionId: id, on() { subscribed = true; return () => {}; } });
    const stop = await qualification;
    stop("deadline");
    try { unlinkSync(path); } finally { rmdirSync(dir); }
  }
  assert.equal(subscribed, false);
});