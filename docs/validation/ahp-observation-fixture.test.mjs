import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { createObserver } from "./ahp-observation-fixture.mjs";

const RUNNING = 1 << 3;
const INPUT_NEEDED = RUNNING | (1 << 4);
function fixture(t) {
  const parent = mkdtempSync(join(tmpdir(), "orkworks-ahp-fixture-"));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  const a = join(parent, "workspace-a"), b = join(parent, "workspace-b");
  mkdirSync(a); mkdirSync(b);
  return { a, aUri: pathToFileURL(a).href, bUri: pathToFileURL(b).href };
}
function summary(resource, workingDirectories, status) {
  return { resource, provider: "copilot", title: "Same title", workingDirectories, status,
    createdAt: "2026-12-01T00:00:00Z", modifiedAt: "2026-12-01T00:00:01Z" };
}
function connect(observer) {
  const generation = observer.connect();
  assert.equal(observer.outbound().at(-1).method, "initialize");
  observer.acceptInitialize(generation, "0.3.0");
  return generation;
}
function page(observer, generation, result) {
  observer.page(generation, observer.outbound().at(-1).id, result);
}

test("only one verified local directory in the selected workspace is observed", t => {
  const { a, aUri, bUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  page(observer, generation, { items: [
    summary("ahp-session:/match", [aUri], RUNNING),
    summary("ahp-session:/other", [bUri], INPUT_NEEDED),
    summary("ahp-session:/absent", undefined, INPUT_NEEDED),
    summary("ahp-session:/ambiguous", [aUri, bUri], INPUT_NEEDED),
    summary("ahp-session:/remote", ["file://remote-host/share/workspace-a"], INPUT_NEEDED),
    summary("ahp-session:/not-file", ["https://example.invalid/workspace-a"], INPUT_NEEDED),
    summary("ahp-session:/invalid-status", [aUri], 1 << 4),
  ] });
  assert.deepEqual(observer.snapshot().sessions, [
    { key: "host-a\u0000ahp-session:/match", attention: "working" },
  ]);
  assert.deepEqual(observer.snapshot().alerts, []);

  const otherHost = createObserver({ hostId: "host-b", workspaceRoot: a });
  const otherGeneration = connect(otherHost);
  page(otherHost, otherGeneration, { items: [summary("ahp-session:/match", [aUri], INPUT_NEEDED)] });
  const otherSnapshot = otherHost.snapshot();
  assert.deepEqual(otherSnapshot.sessions, [
    { key: "host-b\u0000ahp-session:/match", attention: "needs_you" },
  ]);
  assert.deepEqual(otherSnapshot.alerts, ["host-b\u0000ahp-session:/match"]);
});

test("disconnect clears attention and an overlapping refresh requires a clean catalogue", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const first = connect(observer);
  page(observer, first, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.deepEqual(observer.snapshot().alerts, ["host-a\u0000ahp-session:/one"]);
  observer.notification(first, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { modifiedAt: "2026-12-01T00:00:02Z" },
  } });
  assert.deepEqual(observer.snapshot().alerts, []);

  observer.disconnect();
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  const second = connect(observer);
  observer.notification(second, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { status: RUNNING },
  } });
  page(observer, first, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.equal(observer.snapshot().freshness, "refreshing");
  page(observer, second, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  const third = connect(observer);
  page(observer, third, { items: [summary("ahp-session:/one", [aUri], RUNNING)] });
  assert.deepEqual(observer.snapshot(), { freshness: "current", sessions: [
    { key: "host-a\u0000ahp-session:/one", attention: "working" },
  ], alerts: [] });
  observer.notification(third, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { status: INPUT_NEEDED },
  } });
  assert.deepEqual(observer.snapshot().alerts, ["host-a\u0000ahp-session:/one"]);
});

test("a buffered notification cannot override a newer catalogue summary", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  observer.notification(generation, { method: "root/sessionAdded", params: {
    channel: "ahp-root://", summary: summary("ahp-session:/one", [aUri], INPUT_NEEDED),
  } });
  page(observer, generation, { items: [{ ...summary("ahp-session:/one", [aUri], RUNNING),
    modifiedAt: "2026-12-01T00:00:02Z" }] });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
});

test("a delayed same-generation page cannot complete a different cursor request", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  const firstRequestId = observer.outbound().at(-1).id;
  observer.page(generation, firstRequestId, {
    items: [summary("ahp-session:/one", [aUri], RUNNING)], nextCursor: "page-2",
  });
  assert.equal(observer.outbound().at(-1).params.cursor, "page-2");
  observer.page(generation, firstRequestId, {
    items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)],
  });
  assert.deepEqual(observer.snapshot(), { freshness: "refreshing", sessions: [], alerts: [] });
  page(observer, generation, {
    items: [summary("ahp-session:/two", [aUri], INPUT_NEEDED)],
  });
  assert.deepEqual(observer.snapshot().sessions, [
    { key: "host-a\u0000ahp-session:/one", attention: "working" },
    { key: "host-a\u0000ahp-session:/two", attention: "needs_you" },
  ]);
});

test("an explicitly empty next cursor cannot complete the catalogue", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  page(observer, generation, {
    items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)], nextCursor: "",
  });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  assert.deepEqual(observer.outbound().map(message => message.method), ["initialize", "listSessions"]);
});

test("an explicitly null next cursor cannot complete the catalogue", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  page(observer, generation, {
    items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)], nextCursor: null,
  });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
});

test("incomplete pagination stays unavailable and outbound messages remain read-only", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const generation = connect(observer);
  page(observer, generation, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)], nextCursor: "page-2" });
  assert.deepEqual(observer.snapshot(), { freshness: "refreshing", sessions: [], alerts: [] });
  page(observer, generation, { items: [], nextCursor: "page-2" });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  observer.close();
  assert.deepEqual(observer.outbound().map(message => message.method), [
    "initialize", "listSessions", "listSessions", "unsubscribe",
  ]);
  assert.deepEqual(observer.outbound().map(({ jsonrpc, id }) => ({ jsonrpc, id })), [
    { jsonrpc: "2.0", id: 1 }, { jsonrpc: "2.0", id: 2 },
    { jsonrpc: "2.0", id: 3 }, { jsonrpc: "2.0", id: undefined },
  ]);
  assert.deepEqual(observer.outbound()[0].params.initialSubscriptions, ["ahp-root://"]);
  assert.deepEqual(observer.outbound()[1].params, { channel: "ahp-root://", limit: 50 });
  assert.deepEqual(observer.outbound()[2].params, { channel: "ahp-root://", limit: 50, cursor: "page-2" });
});

test("a continuing wait is not alerted again after reconnect, but a later wait is", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const first = connect(observer);
  page(observer, first, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.equal(observer.snapshot().alerts.length, 1);
  observer.disconnect();
  const second = connect(observer);
  page(observer, second, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.deepEqual(observer.snapshot().alerts, []);
  observer.notification(second, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { status: INPUT_NEEDED },
  } });
  assert.deepEqual(observer.snapshot().alerts, []);
  observer.notification(second, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { status: RUNNING },
  } });
  observer.snapshot();
  observer.notification(second, { method: "root/sessionSummaryChanged", params: {
    channel: "ahp-root://", session: "ahp-session:/one", changes: { status: INPUT_NEEDED },
  } });
  assert.deepEqual(observer.snapshot().alerts, ["host-a\u0000ahp-session:/one"]);
});

test("removed waits, unsupported protocol and stalled pagination remain unavailable", t => {
  const { a, aUri } = fixture(t);
  const observer = createObserver({ hostId: "host-a", workspaceRoot: a });
  const first = connect(observer);
  page(observer, first, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  observer.snapshot();
  observer.disconnect();
  const second = connect(observer);
  observer.notification(second, { method: "root/sessionRemoved", params: {
    channel: "ahp-root://", session: "ahp-session:/one",
  } });
  page(observer, second, { items: [summary("ahp-session:/one", [aUri], INPUT_NEEDED)] });
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  const settled = connect(observer);
  page(observer, settled, { items: [] });
  assert.deepEqual(observer.snapshot(), { freshness: "current", sessions: [], alerts: [] });
  const third = connect(observer);
  page(observer, third, { items: [], nextCursor: "page-2" });
  observer.expire(third);
  assert.deepEqual(observer.snapshot(), { freshness: "unavailable", sessions: [], alerts: [] });
  const outboundCount = observer.outbound().length;
  const fourth = observer.connect();
  observer.acceptInitialize(fourth, "unsupported-version");
  assert.equal(observer.snapshot().freshness, "unavailable");
  assert.equal(observer.outbound().length, outboundCount + 1);
});
