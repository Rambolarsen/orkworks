import test from "node:test";
import assert from "node:assert/strict";

import {
  startAbortablePolling,
  startSessionPolling,
  type PollScheduler,
} from "../src/sessionPolling.ts";

function deferred(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

test("background session polls wait for the previous refresh to settle", async () => {
  const first = deferred();
  const scheduled: Array<() => void> = [];
  let refreshes = 0;
  const scheduler: PollScheduler = {
    set(callback, delayMs) {
      assert.equal(delayMs, 2_000);
      scheduled.push(callback);
      return callback;
    },
    clear() {},
  };

  const stop = startSessionPolling(async () => {
    refreshes += 1;
    await first.promise;
  }, 2_000, scheduler);

  await flushMicrotasks();
  assert.equal(refreshes, 1);
  assert.equal(scheduled.length, 0);

  first.resolve();
  await flushMicrotasks();
  assert.equal(scheduled.length, 1);

  scheduled.shift()!();
  await flushMicrotasks();
  assert.equal(refreshes, 2);
  stop();
});

test("stopping an unresolved poll prevents it from scheduling again", async () => {
  const first = deferred();
  const scheduled: Array<() => void> = [];
  const scheduler: PollScheduler = {
    set(callback) {
      scheduled.push(callback);
      return callback;
    },
    clear() {},
  };

  const stop = startSessionPolling(() => first.promise, 2_000, scheduler);
  stop();
  first.resolve();
  await flushMicrotasks();

  assert.equal(scheduled.length, 0);
});

test("abortable polling aborts the in-flight signal on stop and prevents further refreshes", async () => {
  const first = deferred();
  let capturedSignal: AbortSignal | undefined;
  let calls = 0;
  const timers = new Map<number, { callback: () => void; delayMs: number }>();
  let nextId = 1;
  const scheduler: PollScheduler = {
    set(callback, delayMs) {
      const id = nextId++;
      timers.set(id, { callback, delayMs });
      return id;
    },
    clear(handle) {
      timers.delete(handle as number);
    },
  };

  const poller = startAbortablePolling(async (signal) => {
    calls += 1;
    capturedSignal = signal;
    await first.promise;
  }, 5_000, 10_000, scheduler);

  await flushMicrotasks();
  assert.equal(calls, 1);
  assert.equal(capturedSignal?.aborted, false);

  poller.stop();
  assert.equal(capturedSignal?.aborted, true);

  first.resolve();
  await flushMicrotasks();
  assert.equal(calls, 1);
  assert.equal(timers.size, 0);
});

test("abortable polling aborts a stalled request when the per-request timeout expires", async () => {
  const stalled = deferred();
  let capturedSignal: AbortSignal | undefined;
  const timers = new Map<number, { callback: () => void; delayMs: number }>();
  let nextId = 1;
  const scheduler: PollScheduler = {
    set(callback, delayMs) {
      const id = nextId++;
      timers.set(id, { callback, delayMs });
      return id;
    },
    clear(handle) {
      timers.delete(handle as number);
    },
  };

  const poller = startAbortablePolling(async (signal) => {
    capturedSignal = signal;
    await stalled.promise;
  }, 5_000, 10_000, scheduler);

  await flushMicrotasks();
  assert.equal(capturedSignal?.aborted, false);
  const timeoutEntry = [...timers.values()].find((entry) => entry.delayMs === 10_000);
  assert.ok(timeoutEntry, "expected a per-request timeout timer");

  timeoutEntry.callback();
  assert.equal(capturedSignal?.aborted, true);

  poller.stop();
  stalled.resolve();
  await flushMicrotasks();
});

test("abortable polling coalesces rapid triggers while in flight into a single follow-up without overlapping", async () => {
  const first = deferred();
  const second = deferred();
  let inFlight = 0;
  let maxConcurrent = 0;
  let calls = 0;
  const timers = new Map<number, { callback: () => void; delayMs: number }>();
  let nextId = 1;
  const scheduler: PollScheduler = {
    set(callback, delayMs) {
      const id = nextId++;
      timers.set(id, { callback, delayMs });
      return id;
    },
    clear(handle) {
      timers.delete(handle as number);
    },
  };

  const poller = startAbortablePolling(async () => {
    calls += 1;
    inFlight += 1;
    maxConcurrent = Math.max(maxConcurrent, inFlight);
    try {
      if (calls === 1) await first.promise;
      else if (calls === 2) await second.promise;
    } finally {
      inFlight -= 1;
    }
  }, 5_000, 10_000, scheduler);

  await flushMicrotasks();
  assert.equal(calls, 1);

  poller.trigger();
  poller.trigger();
  poller.trigger();
  await flushMicrotasks();
  assert.equal(calls, 1, "triggers while in flight must not start overlapping requests");

  first.resolve();
  await flushMicrotasks();
  assert.equal(calls, 2, "coalesced triggers must run a single follow-up after settle");
  assert.equal(maxConcurrent, 1);

  second.resolve();
  await flushMicrotasks();
  assert.equal(calls, 2);
  poller.stop();
});
