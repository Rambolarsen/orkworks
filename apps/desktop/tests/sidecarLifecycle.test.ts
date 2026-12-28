import test from "node:test";
import assert from "node:assert/strict";

import { createBackendRestorationCoordinator } from "../electron/backendRestoration.ts";
import { createSidecarLifecycle, type SidecarLifecycle, type SidecarState } from "../electron/sidecarLifecycle.ts";

type Listener = (...args: any[]) => void;

class FakeStream {
  private readonly listeners = new Map<string, Listener[]>();

  on(event: "data", listener: Listener): this {
    this.listeners.set(event, [...(this.listeners.get(event) ?? []), listener]);
    return this;
  }

  emit(data: string): void {
    for (const listener of this.listeners.get("data") ?? []) listener(Buffer.from(data));
  }
}

class FakeProcess {
  readonly stdout = new FakeStream();
  private readonly listeners = new Map<string, Listener[]>();
  killed = false;
  killCount = 0;

  on(event: "exit" | "error", listener: Listener): this {
    this.listeners.set(event, [...(this.listeners.get(event) ?? []), listener]);
    return this;
  }

  kill(): void {
    this.killed = true;
    this.killCount += 1;
  }

  exit(code: number | null): void {
    for (const listener of this.listeners.get("exit") ?? []) listener(code);
  }

  error(error: Error): void {
    for (const listener of this.listeners.get("error") ?? []) listener(error);
  }
}

class FakeTimers {
  private nextId = 1;
  private currentTimeMs = 0;
  private readonly timers = new Map<number, { callback: () => void; dueAtMs: number }>();
  readonly scheduledDelays: number[] = [];

  setTimeout = (callback: () => void, delayMs: number): number => {
    const id = this.nextId++;
    this.scheduledDelays.push(delayMs);
    this.timers.set(id, { callback, dueAtMs: this.currentTimeMs + delayMs });
    return id;
  };

  clearTimeout = (id: number): void => {
    this.timers.delete(id);
  };

  runNext(): void {
    const next = [...this.timers.entries()]
      .sort(([, left], [, right]) => left.dueAtMs - right.dueAtMs)
      .at(0);
    assert.ok(next, "expected a pending timer");
    this.timers.delete(next[0]);
    this.currentTimeMs = next[1].dueAtMs;
    next[1].callback();
  }

  advanceBy(delayMs: number): void {
    const targetTimeMs = this.currentTimeMs + delayMs;
    while (true) {
      const next = [...this.timers.entries()]
        .filter(([, timer]) => timer.dueAtMs <= targetTimeMs)
        .sort(([, left], [, right]) => left.dueAtMs - right.dueAtMs)
        .at(0);
      if (!next) break;
      this.timers.delete(next[0]);
      this.currentTimeMs = next[1].dueAtMs;
      next[1].callback();
    }
    this.currentTimeMs = targetTimeMs;
  }

  elapseWithoutCallbacks(delayMs: number): void {
    this.currentTimeMs += delayMs;
  }

  now = (): number => {
    return this.currentTimeMs;
  }

  get size(): number {
    return this.timers.size;
  }
}

function createHarness(
  spawn?: (cwd: string) => FakeProcess,
  options: { onClaudeStatus?: (label: string) => void; cleanupTimeoutMs?: number; requestShutdown?: (port: number, signal: AbortSignal) => Promise<void> } = {},
) {
  const processes: FakeProcess[] = [];
  const spawnProcess = spawn ?? (() => {
    const process = new FakeProcess();
    processes.push(process);
    return process;
  });
  const timers = new FakeTimers();
  const states: SidecarState[] = [];
  const unavailable: string[] = [];
  const unexpectedExits: string[] = [];
  const ready: number[] = [];
  const lifecycle = createSidecarLifecycle({
    spawn: spawnProcess,
    onClaudeStatus: options.onClaudeStatus,
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
    now: timers.now,
    callbacks: {
      onReady: (port) => ready.push(port),
      onUnavailable: (message) => unavailable.push(message),
      onUnexpectedExit: (message) => unexpectedExits.push(message),
      onState: (state) => states.push(state),
    },
    readinessTimeoutMs: 10,
    cleanupTimeoutMs: options.cleanupTimeoutMs,
    requestShutdown: options.requestShutdown,
  });

  return { lifecycle, processes, timers, states, unavailable, unexpectedExits, ready };
}

test("rejects readiness when the process exits before publishing a port", async () => {
  const { lifecycle, processes } = createHarness();
  const readiness = lifecycle.start("/workspace");

  processes[0].exit(1);

  await assert.rejects(readiness, /exited before readiness/i);
});

test("stopAndWait resolves after the requested child exits", async () => {
  const { lifecycle, processes, timers } = createHarness();
  const readiness = lifecycle.start("C:\\workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4444\n");
  await readiness;
  const stopping = lifecycle.stopAndWait(1000);

  processes[0].exit(0);

  await assert.doesNotReject(stopping);
  assert.equal(timers.size, 0);
});

test("stopAndWait resolves after stopping before readiness", async () => {
  const { lifecycle, processes, timers } = createHarness();
  const readiness = lifecycle.start("/workspace");
  const stopping = lifecycle.stopAndWait(1000);

  processes[0].exit(0);

  await assert.rejects(readiness, /stopped before readiness/i);
  await assert.doesNotReject(stopping);
  assert.equal(timers.size, 0);
});

test("stopAndWait rejects unbounded or negative timeouts", async () => {
  for (const timeoutMs of [-1, Number.POSITIVE_INFINITY, Number.NaN]) {
    const { lifecycle } = createHarness();

    await assert.rejects(lifecycle.stopAndWait(timeoutMs), /finite and non-negative/i);
  }
});

test("stopAndWait rejects on timeout without starting a replacement", async () => {
  const { lifecycle, processes, timers } = createHarness();
  const readiness = lifecycle.start("C:\\workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4444\n");
  await readiness;
  const stopping = lifecycle.stopAndWait(50);

  timers.advanceBy(50);

  await assert.rejects(stopping, /timed out/i);
  assert.equal(processes.length, 1);
  assert.equal(processes[0].killCount, 1);
  assert.equal(timers.size, 0);
});

test("starts the next generation only after the old process exits", async () => {
  const { lifecycle, processes } = createHarness();
  const first = lifecycle.start("/one");
  processes[0].stdout.emit("ORKWORKSD_PORT=4556\n");
  await first;
  const stopped = lifecycle.stop();
  processes[0].exit(0);
  await stopped;

  const second = lifecycle.start("/two");

  processes[1].stdout.emit("ORKWORKSD_PORT=4567\n");

  assert.equal(await second, 4567);
});

test("stop resolves only after the owned process exits", async () => {
  const { lifecycle, processes } = createHarness();
  const readiness = lifecycle.start("/workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4567\n");
  await readiness;

  let stopped = false;
  const cleanup = lifecycle.stop().then(() => {
    stopped = true;
  });
  await Promise.resolve();
  assert.equal(stopped, false);

  processes[0].exit(0);
  await cleanup;
  assert.equal(stopped, true);
});

test("does not automatically replace an unexpectedly exited sidecar without ownership proof", async () => {
  const { lifecycle, processes, timers, states } = createHarness();
  const initial = lifecycle.start("/workspace");
  processes[0].exit(1);
  await assert.rejects(initial, /exited before readiness/i);

  assert.equal(timers.size, 0);
  assert.equal(processes.length, 1);
  assert.equal(states.at(-1), "failed");

  const retry = lifecycle.retry();
  await assert.rejects(retry, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_failed");
    return true;
  });
  assert.equal(processes.length, 1);
});

test("cleanup timeout rejects with a typed failure and blocks replacement while the old sidecar runs", async () => {
  const { lifecycle, processes, timers } = createHarness(undefined, { cleanupTimeoutMs: 5 });
  const readiness = lifecycle.start("/workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4567\n");
  await readiness;

  const cleanup = lifecycle.stop();
  timers.advanceBy(5);
  await assert.rejects(cleanup, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_timeout");
    return true;
  });

  const replacement = lifecycle.start("/next");
  assert.equal(processes.length, 1);
  await assert.rejects(replacement, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_timeout");
    return true;
  });
});

test("cleanup timeout remains sticky after process exit and blocks start and retry", async () => {
  const { lifecycle, processes, timers } = createHarness(undefined, { cleanupTimeoutMs: 5 });
  const readiness = lifecycle.start("/workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4567\n");
  await readiness;

  const cleanup = lifecycle.stop();
  timers.advanceBy(5);
  await assert.rejects(cleanup, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_timeout");
    return true;
  });

  processes[0].exit(0);

  const startResult = lifecycle.start("/replacement").then(
    () => null,
    (error: unknown) => error,
  );
  assert.equal(processes.length, 1, "a timed-out cleanup must remain a replacement tombstone after exit");
  const startError = await startResult;
  assert.equal((startError as { code?: string }).code, "cleanup_timeout");

  const retryResult = lifecycle.retry().then(
    () => null,
    (error: unknown) => error,
  );
  assert.equal(processes.length, 1, "retry must remain blocked until native ownership proof");
  const retryError = await retryResult;
  assert.equal((retryError as { code?: string }).code, "cleanup_timeout");
});

test("unexpected exit reports unresolved ownership and blocks replacement without an ownership receipt", async () => {
  const { lifecycle, processes, unavailable, unexpectedExits } = createHarness();
  const readiness = lifecycle.start("/workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4444\n");
  await readiness;

  processes[0].exit(9);

  assert.match(unavailable.at(-1) ?? "", /exited/i);
  assert.match(unexpectedExits.at(-1) ?? "", /ownership.*unresolved/i);

  const blockedReplacement = lifecycle.start("/replacement");
  await assert.rejects(blockedReplacement, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_failed");
    assert.match((error as Error).message, /ownership.*unresolved/i);
    return true;
  });
  assert.equal(processes.length, 1, "an unresolved generation must not spawn a replacement");

  await assert.rejects(lifecycle.stop(), /ownership.*unresolved/i);
  const stillBlockedReplacement = lifecycle.retry();
  await assert.rejects(stillBlockedReplacement, (error: unknown) => {
    assert.equal((error as { code?: string }).code, "cleanup_failed");
    assert.match((error as Error).message, /ownership.*unresolved/i);
    return true;
  });
  assert.equal(processes.length, 1, "process exit is not a descendant ownership receipt");
});

test("an intentionally stopped generation can be replaced after its process exits", async () => {
  const { lifecycle, processes } = createHarness();
  const first = lifecycle.start("/workspace");
  processes[0].stdout.emit("ORKWORKSD_PORT=4444\n");
  await first;

  const stopped = lifecycle.stop();
  processes[0].exit(0);
  await stopped;

  const replacement = lifecycle.start("/replacement");
  processes[1].stdout.emit("ORKWORKSD_PORT=4555\n");
  assert.equal(await replacement, 4555);
});

test("rejects readiness when spawn emits an error", async () => {
  const { lifecycle, processes } = createHarness();
  const readiness = lifecycle.start("/workspace");
  processes[0].error(new Error("permission denied"));

  await assert.rejects(readiness, /permission denied/);
  assert.equal(processes[0].killed, true);
});

test("turns a synchronous spawn failure into rejected readiness and allows explicit retry", async () => {
  let failFirstSpawn = true;
  const { lifecycle, processes, states, unavailable } = createHarness((cwd) => {
    if (failFirstSpawn) {
      failFirstSpawn = false;
      throw new Error(`spawn failed for ${cwd}`);
    }
    const process = new FakeProcess();
    processes.push(process);
    return process;
  });

  const first = lifecycle.start("/missing-sidecar-cwd");

  await assert.rejects(first, /spawn failed for \/missing-sidecar-cwd/);
  assert.deepEqual(states.slice(0, 2), ["starting", "failed"]);
  assert.deepEqual(unavailable, ["spawn failed for /missing-sidecar-cwd"]);

  const retry = lifecycle.retry();
  processes[0].stdout.emit("ORKWORKSD_PORT=7890\n");

  assert.equal(await retry, 7890);
});

test("a synchronous explicit-retry failure rejects the wired restoration readiness", async () => {
  const timers = new FakeTimers();
  const failures: string[] = [];
  const restoration = createBackendRestorationCoordinator({
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
    onReady: () => {},
    onFailure: (error) => failures.push(error.message),
  });
  const lifecycle = createSidecarLifecycle({
    spawn: () => {
      throw new Error("spawn failed at /absolute/sidecar");
    },
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
    now: timers.now,
    callbacks: {
      onReady: () => {},
      onUnavailable: (message) => restoration.fail(new Error(message)),
      onState: (state) => {
        if (state === "starting") restoration.beginGeneration();
      },
    },
  });

  const initial = lifecycle.start("/workspace");
  const initialRestoration = restoration.getReadiness();
  await assert.rejects(initial, /spawn failed/);
  await assert.rejects(initialRestoration, /spawn failed/);

  const retry = lifecycle.retry();
  const retryRestoration = restoration.getReadiness();
  await assert.rejects(retry, /spawn failed/);
  await assert.rejects(retryRestoration, /spawn failed/);
  assert.deepEqual(failures, ["spawn failed at /absolute/sidecar", "spawn failed at /absolute/sidecar"]);
});

test("rejects readiness when publishing a port times out", async () => {
  const { lifecycle, processes, timers } = createHarness();
  const readiness = lifecycle.start("/workspace");

  timers.runNext();

  await assert.rejects(readiness, /timed out/i);
  assert.equal(processes[0].killed, true);
});

test("waits for the complete port announcement across stdout chunks", async () => {
  const { lifecycle, processes, ready } = createHarness();
  const readiness = lifecycle.start("/workspace");

  processes[0].stdout.emit("ORKWORKSD_PORT=43");
  assert.deepEqual(ready, []);
  processes[0].stdout.emit("21\r");
  assert.deepEqual(ready, []);
  processes[0].stdout.emit("\n");

  assert.equal(await readiness, 4321);
  assert.deepEqual(ready, [4321]);
});

test("rejects announced ports outside the valid TCP range before readiness", async () => {
  for (const announcedPort of ["0", "65536", "-1"]) {
    const { lifecycle, processes } = createHarness();
    const readiness = lifecycle.start("/workspace");
    processes[0].stdout.emit(`ORKWORKSD_PORT=${announcedPort}\n`);

    await assert.rejects(readiness, /invalid port/i);
    assert.equal(processes[0].killed, true);
  }
});

test("still discovers a valid port after noisy pre-readiness stdout", async () => {
  const { lifecycle, processes } = createHarness();
  const readiness = lifecycle.start("/workspace");

  processes[0].stdout.emit("x".repeat(70 * 1024) + "\n");
  processes[0].stdout.emit("ORKWORKSD_PORT=4321\n");

  assert.equal(await readiness, 4321);
});


for (const ending of ["replacement", "disposal"] as const) {
  test(`late process events after ${ending} cannot change the active lifecycle`, async () => {
    const { lifecycle, processes, states, ready, unavailable, unexpectedExits } = createHarness();
    const first = lifecycle.start("/old");
    processes[0].stdout.emit("ORKWORKSD_PORT=4001\n");
    await first;
    if (ending === "replacement") {
      const stopped = lifecycle.stop();
      processes[0].exit(0);
      await stopped;
    } else lifecycle.dispose();
    const second = ending === "replacement" ? lifecycle.start("/replacement") : null;
    const before = { states: states.slice(), ready: ready.slice(), unavailable: unavailable.slice(), unexpectedExits: unexpectedExits.slice() };
    processes[0].stdout.emit("ORKWORKSD_PORT=4999\n");
    processes[0].error(new Error("late old process error"));
    processes[0].exit(1);
    assert.deepEqual({ states, ready, unavailable, unexpectedExits }, before);
    if (second) {
      processes[1].stdout.emit("ORKWORKSD_PORT=4002\n");
      assert.equal(await second, 4002);
      assert.deepEqual(ready, [4001, 4002]);
    }
    lifecycle.dispose();
  });
}


test("graceful stop waits for the acknowledgement even when the exact sidecar has exited", async () => {
  const acknowledgement = Promise.withResolvers<void>();
  const { lifecycle, processes } = createHarness(undefined, {
    requestShutdown: (port) => {
      assert.equal(port, 12701);
      return acknowledgement.promise;
    },
  });
  const ready = lifecycle.start("/original");
  processes[0].stdout.emit("ORKWORKSD_SHUT");
  processes[0].stdout.emit("DOWN=1\r\nORKWORKSD_PORT=12701\r\n");
  await ready;
  const replacement = lifecycle.start("/after");
  processes[0].exit(0);
  await Promise.resolve();
  assert.equal(processes.length, 1);
  assert.equal(processes[0].killCount, 0);
  acknowledgement.resolve();
  await new Promise<void>((done) => setImmediate(done));
  assert.equal(processes.length, 1, "HTTP success and child exit alone cannot authorize replacement");
  processes[0].stdout.emit("ORKWORKSD_SET");
  processes[0].stdout.emit("TLED=1\r\n");
  await new Promise<void>((done) => setImmediate(done));
  assert.equal(processes.length, 2);
  processes[1].stdout.emit("ORKWORKSD_PORT=12702\n");
  assert.equal(await replacement, 12702);
});

test("graceful stop timeout leaves the generation unresolved and blocks replacement", async () => {
  let requestSignal: AbortSignal | undefined;
  const { lifecycle, processes, timers } = createHarness(undefined, {
    cleanupTimeoutMs: 25,
    requestShutdown: (_port, signal) => {
      requestSignal = signal;
      return new Promise(() => {});
    },
  });
  const ready = lifecycle.start("/original");
  processes[0].stdout.emit("ORKWORKSD_SHUT");
  processes[0].stdout.emit("DOWN=1\r\nORKWORKSD_PORT=12701\r\n");
  await ready;
  const stopping = lifecycle.stop();
  await Promise.resolve();
  timers.advanceBy(25);
  await assert.rejects(stopping, { code: "cleanup_timeout" });
  assert.equal(requestSignal?.aborted, true);
  assert.equal(processes[0].killCount, 0);
  await assert.rejects(lifecycle.start("/after"), { code: "cleanup_timeout" });
  assert.equal(processes.length, 1);
});

test("each sidecar generation must advertise coordinated shutdown", async () => {
  const shutdownPorts: number[] = [];
  const { lifecycle, processes } = createHarness(undefined, {
    requestShutdown: async (port) => { shutdownPorts.push(port); },
  });

  const supported = lifecycle.start("/supported");
  processes[0].stdout.emit("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT=12701\n");
  await supported;
  const coordinated = lifecycle.stop();
  await Promise.resolve();
  processes[0].stdout.emit("ORKWORKSD_SETTLED=1\n");
  processes[0].exit(0);
  await coordinated;
  assert.equal(processes[0].killCount, 0);

  const legacy = lifecycle.start("/legacy");
  processes[1].stdout.emit("ORKWORKSD_PORT=12702\n");
  await legacy;
  const stopped = lifecycle.stop();
  assert.equal(processes[1].killCount, 1);
  processes[1].exit(null);
  await stopped;
  assert.deepEqual(shutdownPorts, [12701]);
});

test("advertised shutdown refuses legacy termination without a request handler", async () => {
  const { lifecycle, processes } = createHarness();
  const pending = lifecycle.start("/supported");
  processes[0].stdout.emit("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT=12701\n");
  await pending;
  const stopped = lifecycle.stop();
  assert.equal(processes[0].killCount, 0);
  await assert.rejects(stopped, { code: "cleanup_failed" });
  await assert.rejects(lifecycle.retry(), { code: "cleanup_failed" });
});

test("late receipt cannot win when the timer callback has been delayed", async () => {
  let acknowledge!: () => void;
  const receipt = new Promise<void>((resolve) => { acknowledge = resolve; });
  const { lifecycle, processes, timers } = createHarness(undefined, {
    cleanupTimeoutMs: 20,
    requestShutdown: () => receipt,
  });
  const pending = lifecycle.start("/supported");
  processes[0].stdout.emit("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT=12701\n");
  await pending;
  const stopped = lifecycle.stop();
  await Promise.resolve();
  processes[0].stdout.emit("ORKWORKSD_SETTLED=1\n");
  processes[0].exit(0);
  timers.elapseWithoutCallbacks(20);
  acknowledge();
  await assert.rejects(stopped, { code: "cleanup_timeout" });
  await assert.rejects(lifecycle.retry(), { code: "cleanup_timeout" });
});

test("process error during coordinated stop cannot be cleared by a receipt and clean exit", async () => {
  const { lifecycle, processes } = createHarness(undefined, { requestShutdown: async () => {} });
  const pending = lifecycle.start("/supported");
  processes[0].stdout.emit("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT=12701\n");
  await pending;
  const stopped = lifecycle.stop();
  processes[0].error(new Error("sidecar process error"));
  processes[0].stdout.emit("ORKWORKSD_SETTLED=1\n");
  processes[0].exit(0);
  await assert.rejects(stopped, { code: "cleanup_failed" });
  await assert.rejects(lifecycle.retry(), { code: "cleanup_failed" });
});

test("positive shutdown receipts still require a clean exit", async () => {
  const { lifecycle, processes } = createHarness(undefined, { requestShutdown: async () => {} });
  const pending = lifecycle.start("/supported");
  processes[0].stdout.emit("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT=12701\n");
  await pending;
  const stopped = lifecycle.stop();
  processes[0].stdout.emit("ORKWORKSD_SETTLED=1\n");
  await new Promise<void>((resolve) => setImmediate(resolve));
  processes[0].exit(1);
  await assert.rejects(stopped, { code: "cleanup_failed" });
  await assert.rejects(lifecycle.retry(), { code: "cleanup_failed" });
});

test("Claude comparisons use exact lines only for a ready current sidecar", async () => {
  const labels: string[] = [];
  const { lifecycle, processes, ready } = createHarness(undefined, {
    onClaudeStatus: label => labels.push(label),
  });
  const start = lifecycle.start("/workspace");
  const child = processes[0];
  const prefix = "ORKWORKSD_CLAUDE_V1=";
  child.stdout.emit(prefix + "unknown\nORKWORKSD_PORT=4567\n" + prefix + "wor");
  assert.equal(await start, 4567);
  child.stdout.emit("king\n" + prefix + "idle\n");
  for (const invalid of ["idle private", "idle\r", "idle\0", "Idle", "other", "needs_you\u001b[0m"]) {
    child.stdout.emit(prefix + invalid + "\n");
  }
  child.stdout.emit("x".repeat(100000));
  child.stdout.emit(prefix + "idle\nprivate " + prefix + "idle\n");
  child.stdout.emit("ORKWORKSD_PORT=5678\n");
  for (const value of ["needs_you", "unknown", "jobs_active", "jobs_active_idle_conflict", "jobs_inactive"]) {
    for (const byte of prefix + value + "\n") child.stdout.emit(byte);
  }
  assert.deepEqual(ready, [4567]);
  assert.deepEqual(labels, ["Working", "Idle", "Needs You", "Unknown", "Jobs active",
    "Jobs active (Idle conflict)", "Jobs inactive"]);
  const stopping = lifecycle.stopAndWait(500);
  child.stdout.emit(prefix + "idle\n");
  child.exit(0);
  await stopping;
  const restart = lifecycle.start("/other");
  child.stdout.emit(prefix + "idle\n");
  processes[1].stdout.emit("ORKWORKSD_PORT=7890\n");
  assert.equal(await restart, 7890);
  assert.equal(labels.length, 7);
  lifecycle.dispose();
});
