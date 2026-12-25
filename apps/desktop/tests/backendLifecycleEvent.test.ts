import assert from "node:assert/strict";
import test from "node:test";

import * as backendLifecycleEvents from "../electron/backendLifecycleEvent.ts";

const { canonicalizeBackendLifecycleEvent } = backendLifecycleEvents;

test("picker is a stable replayable lifecycle state with no backend fields", async () => {
  assert.deepEqual(canonicalizeBackendLifecycleEvent({ state: "picker" }), { state: "picker" });
  assert.equal(canonicalizeBackendLifecycleEvent({ state: "picker", port: 1234 }), null);
  const events: unknown[] = [];
  const unsubscribe = backendLifecycleEvents.subscribeBackendLifecycle(
    () => () => {},
    async () => ({ state: "picker" }),
    (event) => events.push(event),
  );
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.deepEqual(events, [{ state: "picker" }]);
  unsubscribe();
});

test("canonicalizes valid lifecycle payloads into new trusted objects", () => {
  const input = {
    state: "ready",
    port: 65535,
    historyDiagnostic: null,
    workspace: {
      path: "/workspace",
      workspaceIdentity: "/workspace",
      repo_root: "/workspace",
      branch: "main",
      dirty: false,
      lastActiveSessionId: null,
      activeHarnessIds: [],
      activeHarnessRevision: 3,
      sessionReadProtocol: 1,
    },
  };
  const event = canonicalizeBackendLifecycleEvent(input);

  assert.deepEqual(event, { state: "ready", port: 65535, workspace: input.workspace, historyDiagnostic: null });
  assert.notEqual(event, input);
  assert.deepEqual(canonicalizeBackendLifecycleEvent({ state: "starting" }), { state: "starting" });
  assert.deepEqual(canonicalizeBackendLifecycleEvent({ state: "failed", message: "offline" }), {
    state: "failed",
    message: "offline",
  });
});

test("canonicalizes deterministic workspace switching states and diagnostics", () => {
  assert.deepEqual(canonicalizeBackendLifecycleEvent({ state: "opening" }), { state: "opening" });
  assert.deepEqual(canonicalizeBackendLifecycleEvent({ state: "closing" }), { state: "closing" });
  assert.deepEqual(canonicalizeBackendLifecycleEvent({
    state: "picker",
    failure: { code: "destination_conflict", message: "already open" },
  }), {
    state: "picker",
    failure: { code: "destination_conflict", message: "already open" },
  });
  assert.deepEqual(canonicalizeBackendLifecycleEvent({
    state: "unresolved",
    failure: { code: "cleanup_failed", message: "did not exit" },
  }), {
    state: "unresolved",
    failure: { code: "cleanup_failed", message: "did not exit" },
  });
  assert.deepEqual(canonicalizeBackendLifecycleEvent({
    state: "unresolved",
    failure: { code: "cleanup_timeout", message: "sidecar cleanup timed out" },
  }), {
    state: "unresolved",
    failure: { code: "cleanup_timeout", message: "sidecar cleanup timed out" },
  });
  assert.equal(canonicalizeBackendLifecycleEvent({ state: "unresolved", failure: { code: "unknown", message: "bad" } }), null);
});

test("rejects extra properties and invalid ready ports", () => {
  assert.equal(canonicalizeBackendLifecycleEvent({
    state: "ready",
    port: 4444,
    historyDiagnostic: null,
    token: "must-not-cross-preload",
    workspacePath: "/private/workspace",
  }), null);
  assert.equal(canonicalizeBackendLifecycleEvent({ state: "ready", port: 4444 }), null);
  assert.equal(canonicalizeBackendLifecycleEvent({ state: "starting", processHandle: 123 }), null);
  assert.equal(canonicalizeBackendLifecycleEvent({ state: "failed", message: "offline", extra: true }), null);

  for (const workspace of [
    { path: "/workspace", workspaceIdentity: "/workspace", repo_root: null, branch: null, dirty: null, lastActiveSessionId: null, activeHarnessIds: "nope", activeHarnessRevision: 0, sessionReadProtocol: 1 },
    { path: "/workspace", workspaceIdentity: "/workspace", repo_root: null, branch: null, dirty: null, lastActiveSessionId: null, activeHarnessIds: [], activeHarnessRevision: 0, sessionReadProtocol: 1, extra: true },
    { path: "/workspace", workspaceIdentity: "/workspace", repo_root: null, branch: null, dirty: null, lastActiveSessionId: null, activeHarnessIds: [], activeHarnessRevision: 0, sessionReadProtocol: 3 },
    { path: "/workspace", workspaceIdentity: "/workspace", repo_root: null, branch: null, dirty: null, lastActiveSessionId: null, activeHarnessIds: [], activeHarnessRevision: 0 },
  ]) {
    assert.equal(canonicalizeBackendLifecycleEvent({ state: "ready", port: 4444, workspace, historyDiagnostic: null }), null);
  }

  for (const port of [0, 65536, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
    assert.equal(canonicalizeBackendLifecycleEvent({
      state: "ready",
      port,
      historyDiagnostic: null,
      workspace: {
        path: "/workspace",
        workspaceIdentity: "/workspace",
        repo_root: null,
        branch: null,
        dirty: null,
        lastActiveSessionId: null,
        activeHarnessIds: [],
        activeHarnessRevision: 0,
        sessionReadProtocol: 1,
      },
    }), null);
  }
});

test("accepts an explicit null workspace on ready (no workspace restored yet)", () => {
  const event = canonicalizeBackendLifecycleEvent({ state: "ready", port: 4444, workspace: null, historyDiagnostic: null });

  assert.deepEqual(event, { state: "ready", port: 4444, workspace: null, historyDiagnostic: null });
});

test("snapshots lifecycle fields exactly once before forwarding them", () => {
  let messageReads = 0;
  const input = {
    state: "failed",
    get message() {
      messageReads += 1;
      return messageReads === 1 ? "offline" : 42;
    },
  };

  assert.deepEqual(canonicalizeBackendLifecycleEvent(input), {
    state: "failed",
    message: "offline",
  });
  assert.equal(messageReads, 1);
});

test("a late-subscriber snapshot reaches only that subscriber and loses to newer live state", async () => {
  const subscribeBackendLifecycle = (
    backendLifecycleEvents as typeof backendLifecycleEvents & {
      subscribeBackendLifecycle?: (
        registerLive: (listener: (data: unknown) => void) => () => void,
        loadSnapshot: () => Promise<unknown>,
        callback: (event: unknown) => void,
      ) => () => void;
    }
  ).subscribeBackendLifecycle;
  assert.equal(typeof subscribeBackendLifecycle, "function");

  const listeners = new Set<(data: unknown) => void>();
  const registerLive = (listener: (data: unknown) => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  const firstEvents: unknown[] = [];
  const secondEvents: unknown[] = [];
  const firstSnapshot = Promise.resolve({ state: "starting" });
  let resolveSecondSnapshot!: (value: unknown) => void;
  const secondSnapshot = new Promise<unknown>((resolve) => {
    resolveSecondSnapshot = resolve;
  });

  const unsubscribeFirst = subscribeBackendLifecycle!(registerLive, () => firstSnapshot, (event) => {
    firstEvents.push(event);
  });
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.deepEqual(firstEvents, [{ state: "starting" }]);

  const unsubscribeSecond = subscribeBackendLifecycle!(registerLive, () => secondSnapshot, (event) => {
    secondEvents.push(event);
  });
  const ready = {
    state: "ready",
    port: 4321,
    historyDiagnostic: null,
    workspace: {
      path: "/workspace",
      workspaceIdentity: "/workspace",
      repo_root: null,
      branch: null,
      dirty: null,
      lastActiveSessionId: null,
      activeHarnessIds: [],
      activeHarnessRevision: 0,
      sessionReadProtocol: 1,
    },
  };
  for (const listener of listeners) listener(ready);
  resolveSecondSnapshot({ state: "starting" });
  await new Promise<void>((resolve) => setImmediate(resolve));

  assert.deepEqual(firstEvents, [{ state: "starting" }, ready]);
  assert.deepEqual(secondEvents, [ready]);

  unsubscribeFirst();
  unsubscribeSecond();
  assert.equal(listeners.size, 0);
});
