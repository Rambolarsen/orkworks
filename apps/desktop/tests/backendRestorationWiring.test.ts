import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { revokePeonBeforePreferenceChange } from "../electron/privacyAuthority.ts";
import { EventEmitter } from "node:events";
import test from "node:test";
import type { BackendLifecycleWorkspace, WorkspaceHistoryDiagnostic } from "../electron/backendLifecycleEvent.ts";
import { createSettingsRecovery, DEFAULT_SETTINGS, settingsPath, settingsWithPeonSelection, writeSettings, type AppSettings } from "../electron/settingsMemory.ts";
import type { SidecarProcess } from "../electron/sidecarLifecycle.ts";
import {
  createWorkspaceRuntime,
  StaleBackendGenerationError,
  type WorkspaceRuntimeOptions,
} from "../electron/workspaceRuntime.ts";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const settle = () => new Promise<void>((resolve) => setImmediate(resolve));

class FakeSidecarProcess extends EventEmitter implements SidecarProcess {
  stdout = new EventEmitter();
  stderr = new EventEmitter();
  pid: number;
  killed = false;
  exited = false;
  killSignals: Array<NodeJS.Signals | number | undefined> = [];
  autoExitOnKill = true;

  constructor(pid: number) {
    super();
    this.pid = pid;
  }

  emitReady(port: number): void {
    this.stdout.emit("data", Buffer.from(`ORKWORKSD_PORT=${port}\n`));
  }

  emitExit(code: number | null = 0, signal: NodeJS.Signals | null = null): void {
    if (this.exited) return;
    this.exited = true;
    this.emit("exit", code, signal);
  }

  kill(signal?: NodeJS.Signals | number): boolean {
    this.killed = true;
    this.killSignals.push(signal);
    if (this.autoExitOnKill && !this.exited) {
      queueMicrotask(() => this.emitExit(0, typeof signal === "string" ? signal : null));
    }
    return true;
  }
}

function makeWorkspace(workspacePath: string, activeHarnessRevision = 1): BackendLifecycleWorkspace {
  return {
    path: workspacePath,
    workspaceIdentity: workspacePath,
    repo_root: null,
    branch: null,
    dirty: false,
    lastActiveSessionId: null,
    activeHarnessIds: [],
    activeHarnessRevision,
  };
}

interface FixtureOptions {
  initialSettings?: AppSettings;
  authorityFetch?: typeof fetch;
  prepareProviderSettings?: WorkspaceRuntimeOptions["prepareProviderSettings"];
  duringProviderSettingsRestore?: WorkspaceRuntimeOptions["duringProviderSettingsRestore"];
  assertProviderSettingsRestored?: WorkspaceRuntimeOptions["assertProviderSettingsRestored"];
  onProviderSettingsRestored?: WorkspaceRuntimeOptions["onProviderSettingsRestored"];
  queued?: Promise<void>;
  providerBody?: Promise<unknown>;
  pushResponse?: Promise<Response>;
  pushResponder?: () => Response;
  workspaceResponse?: (port: number, init?: { signal?: AbortSignal }) => Promise<Response>;
  retentionResponse?: (port: number, init?: { jsonBody?: unknown; signal?: AbortSignal }) => Promise<Response>;
  forgetWorkspacePath?: WorkspaceRuntimeOptions["forgetWorkspacePath"];
  initialHistoryDiagnostic?: WorkspaceHistoryDiagnostic | null;
  restorationTimeoutMs?: number;
  retentionRetryDelaysMs?: readonly number[];
}

function createRuntimeFixture(options: FixtureOptions = {}) {
  const initialSettings = structuredClone(options.initialSettings ?? DEFAULT_SETTINGS);
  let currentSettings: AppSettings = structuredClone(initialSettings);
  const writes: AppSettings[] = [];
  const requests: string[] = [];
  const processes: FakeSidecarProcess[] = [];
  const tokens: string[] = [];
  let clears = 0;
  let nextPid = 5000;
  let tokenSeq = 0;

  const sidecarSend: NonNullable<WorkspaceRuntimeOptions["sidecarSend"]> = async (port, endpoint, init) => {
    if (endpoint === "workspace") {
      if (options.workspaceResponse) {
        return options.workspaceResponse(port, init);
      }
      const body = init?.jsonBody as { path?: string } | undefined;
      const wsPath = body?.path ?? "/workspace";
      return new Response(JSON.stringify(makeWorkspace(wsPath)), { status: 200 });
    }
    if (endpoint === "settings/retention") {
      if (options.retentionResponse) {
        return options.retentionResponse(port, init);
      }
      return new Response(null, { status: 204 });
    }
    if (endpoint === "providers") {
      requests.push("catalog");
      return {
        ok: true,
        status: 200,
        json: async () => options.providerBody ?? {
          providers: [{ id: "replacement-provider", label: "Replacement" }],
        },
      } as unknown as Response;
    }
    return new Response(null, { status: 404 });
  };

  const fetchImpl: typeof fetch = async (input, init) => {
    if (String(input).endsWith("/settings/privacy/authority")) {
      requests.push(`authority:${init?.method}`);
      if (options.authorityFetch) return options.authorityFetch(input, init);
      throw Error("Unexpected authority request");
    }
    requests.push("push");
    if (options.pushResponder) return options.pushResponder();
    if (options.pushResponse) {
      return options.pushResponse;
    }
    init?.signal?.throwIfAborted();
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };

  const runtime = createWorkspaceRuntime({
    generateToken: () => {
      const token = `token-${++tokenSeq}`;
      tokens.push(token);
      return token;
    },
    spawnSidecar: () => {
      const proc = new FakeSidecarProcess(++nextPid);
      processes.push(proc);
      return proc;
    },
    sidecarSend,
    fetch: fetchImpl,
    validateDestination: (candidate) => candidate,
    canonicalizePath: (candidate) => candidate,
    rememberWorkspacePath: () => ({ diagnostic: null }),
    forgetWorkspacePath: options.forgetWorkspacePath ?? (async () => ({ historyDiagnostic: null, navigationDiagnostic: null })),
    getSettings: () => currentSettings,
    writeSettings: (next) => {
      writes.push(next);
      currentSettings = next;
    },
    enqueueSettingsWrite: async (operation) => {
      if (options.queued) await options.queued;
      return operation();
    },
    prepareProviderSettings: options.prepareProviderSettings,
    duringProviderSettingsRestore: options.duringProviderSettingsRestore,
    assertProviderSettingsRestored: options.assertProviderSettingsRestored,
    onProviderSettingsRestored: options.onProviderSettingsRestored,
    clearProviderModelsCache: () => {
      clears += 1;
    },
    initialHistoryDiagnostic: options.initialHistoryDiagnostic ?? null,
    timers: {
      setTimeout: (cb, ms) => setTimeout(cb, ms),
      clearTimeout: (timer) => clearTimeout(timer as NodeJS.Timeout),
      now: () => Date.now(),
      ...(options.restorationTimeoutMs === undefined ? {} : { restorationTimeoutMs: options.restorationTimeoutMs }),
      ...(options.retentionRetryDelaysMs === undefined ? {} : { retentionRetryDelaysMs: options.retentionRetryDelaysMs }),
    },
    logger: { log() {}, warn() {}, error() {} },
  });

  async function openReady(wsPath: string, port: number): Promise<FakeSidecarProcess> {
    const startCount = processes.length;
    const opening = runtime.openWorkspace(wsPath);
    await settle();
    const proc = processes[startCount];
    assert.ok(proc, `expected spawned sidecar for ${wsPath}`);
    proc.emitReady(port);
    const result = await opening;
    assert.equal(result.ok, true);
    return proc;
  }

  return {
    runtime,
    processes,
    tokens,
    initialSettings,
    settings: () => currentSettings,
    writes,
    requests,
    clears: () => clears,
    openReady,
  };
}

test("cancelled provider replay waiting in the settings queue has no effects", async () => {
  const queued = deferred<void>();
  const fixture = createRuntimeFixture({ queued: queued.promise });

  const opening = fixture.runtime.openWorkspace("/ws-queued");
  await settle();
  fixture.processes[0].emitReady(4001);
  await settle();

  // Unexpected sidecar exit cancels restoration while provider replay waits in the settings queue.
  fixture.processes[0].emitExit(1);
  queued.resolve();
  await opening;
  await settle();

  assert.deepEqual(fixture.requests, []);
  assert.deepEqual(fixture.writes, []);
  assert.deepEqual(fixture.settings(), fixture.initialSettings);
  assert.equal(fixture.clears(), 0);
  fixture.runtime.dispose();
});

test("a stale provider catalog body cannot write settings or push them after cancellation", async () => {
  const body = deferred<unknown>();
  const fixture = createRuntimeFixture({ providerBody: body.promise });

  const opening = fixture.runtime.openWorkspace("/ws-stale-catalog");
  await settle();
  fixture.processes[0].emitReady(4001);
  await settle();

  assert.deepEqual(fixture.requests, ["catalog"]);
  fixture.processes[0].emitExit(1);
  body.resolve({ providers: [{ id: "old-workspace-provider", label: "Old workspace" }] });
  await opening;
  await settle();

  assert.deepEqual(fixture.requests, ["catalog"]);
  assert.deepEqual(fixture.writes, []);
  assert.deepEqual(fixture.settings(), fixture.initialSettings);
  assert.equal(fixture.clears(), 0);
  fixture.runtime.dispose();
});

test("current provider replay normalizes, persists, pushes settings, and clears model cache", async () => {
  const fixture = createRuntimeFixture();
  await fixture.openReady("/ws-current", 4002);
  // Secondary restoration steps (retention, provider replay) run asynchronously after workspace readiness.
  await settle();
  await settle();

  assert.equal(fixture.writes.length, 1);
  assert.deepEqual(fixture.requests, ["catalog", "push"]);
  assert.equal(fixture.clears(), 1);
  assert.equal(
    fixture.settings().providers.providers.some((provider) => provider.id === "replacement-provider"),
    true,
  );
  fixture.runtime.dispose();
});

test("a cancelled provider push cannot clear model state for a newer generation", async () => {
  const push = deferred<Response>();
  const fixture = createRuntimeFixture({ pushResponse: push.promise });

  const opening = fixture.runtime.openWorkspace("/ws-stale-push");
  await settle();
  fixture.processes[0].emitReady(4001);
  await settle();

  assert.deepEqual(fixture.requests, ["catalog", "push"]);
  fixture.processes[0].emitExit(1);
  push.resolve(new Response(JSON.stringify({ ok: true }), { status: 200 }));
  await opening;
  await settle();

  assert.equal(fixture.clears(), 0);
  fixture.runtime.dispose();
});

for (const outcome of ["success", "failure"] as const) {
  test(`rejected-workspace history cleanup ${outcome} cannot clear a replacement path or diagnostic`, async () => {
    const removal = deferred<void>();
    let workspaceCalls = 0;

    const fixture = createRuntimeFixture({
      restorationTimeoutMs: 25,
      workspaceResponse: async (_port) => {
        workspaceCalls += 1;
        if (workspaceCalls === 1) {
          return new Response(JSON.stringify({ error: "not found" }), { status: 404 });
        }
        return new Response(JSON.stringify(makeWorkspace("/replacement")), { status: 200 });
      },
      forgetWorkspacePath: async () => {
        await removal.promise;
        if (outcome === "failure") throw new Error("history failure");
        return {
          historyDiagnostic: { code: "history_write_failed", message: "old diagnostic" },
          navigationDiagnostic: null,
        };
      },
    });

    const firstOpen = fixture.runtime.openWorkspace("/old");
    await settle();
    fixture.processes[0].emitReady(4001);

    // Let restoration time out cleanly while forgetWorkspacePath is still pending.
    // The attempted sidecar is stopped cleanly (no sticky unresolved failure).
    const firstResult = await firstOpen;
    assert.equal(firstResult.ok, false);
    assert.equal(fixture.runtime.getLifecycle().state, "picker");

    // Open the replacement workspace before the stale forgetWorkspacePath settles.
    const secondOpen = fixture.runtime.openWorkspace("/replacement");
    await settle();
    fixture.processes[1].emitReady(4002);
    const secondResult = await secondOpen;
    assert.equal(secondResult.ok, true);
    assert.equal(fixture.runtime.getWorkspacePath(), "/replacement");

    removal.resolve();
    await settle();

    assert.equal(fixture.runtime.getWorkspacePath(), "/replacement");
    assert.equal(fixture.runtime.getInitialWorkspaceSnapshot().historyDiagnostic, null);
    fixture.runtime.dispose();
  });
}

test("backend replacement while awaiting readiness cannot dispatch an old runReady operation", async () => {
  const fixture = createRuntimeFixture();
  const proc = await fixture.openReady("/ws-a", 4001);

  let dispatched = false;
  const pending = fixture.runtime.runReady(async () => {
    dispatched = true;
    return "should-not-run";
  });

  // Invalidate generation synchronously before getReadiness() resolves on the microtask queue.
  proc.emitExit(1);

  await assert.rejects(pending, (error: unknown) =>
    error instanceof StaleBackendGenerationError && /workspace changed/i.test(error.message));
  assert.equal(dispatched, false);
  fixture.runtime.dispose();
});

test("backend replacement aborts old runReady operations and fences late results while new work succeeds", async () => {
  const fixture = createRuntimeFixture();
  await fixture.openReady("/ws-a", 4001);

  const oldResult = deferred<string>();
  let oldSignal: AbortSignal | undefined;
  const pending = fixture.runtime.runReady(async ({ port, token, signal }) => {
    assert.equal(port, 4001);
    assert.equal(token, "token-1");
    oldSignal = signal;
    return oldResult.promise;
  });
  await settle();
  assert.equal(oldSignal?.aborted, false);

  // Switch to a replacement workspace.
  const switching = fixture.runtime.openWorkspace("/ws-b");
  await settle();
  assert.equal(oldSignal?.aborted, true);
  assert.equal(fixture.processes.length, 2);
  fixture.processes[1].emitReady(4002);
  const switchResult = await switching;
  assert.equal(switchResult.ok, true);

  const current = await fixture.runtime.runReady(async ({ port, token, signal, workspacePath }) => {
    assert.equal(port, 4002);
    assert.equal(token, "token-2");
    assert.equal(workspacePath, "/ws-b");
    assert.equal(signal.aborted, false);
    return "current result";
  });

  oldResult.resolve("obsolete result");
  await assert.rejects(pending, (error: unknown) =>
    error instanceof StaleBackendGenerationError && /workspace changed/i.test(error.message));
  assert.equal(current, "current result");
  fixture.runtime.dispose();
});

test("runReady enforces expectedWorkspacePath, expectedBackendUrl, and custom stale messages", async () => {
  const fixture = createRuntimeFixture();
  await fixture.openReady("/ws-a", 4001);

  await assert.rejects(
    fixture.runtime.runReady(async () => "never", {
      expectedWorkspacePath: "/ws-other",
      staleMessage: "Custom stale message",
    }),
    (error: unknown) => error instanceof StaleBackendGenerationError && error.message === "Custom stale message",
  );

  await assert.rejects(
    fixture.runtime.runReady(async () => "never", {
      expectedWorkspacePath: "/ws-a",
      expectedBackendUrl: "http://127.0.0.1:9999",
    }),
    (error: unknown) => error instanceof StaleBackendGenerationError,
  );

  const ok = await fixture.runtime.runReady(
    async ({ url, workspacePath }) => ({ url, workspacePath }),
    { expectedWorkspacePath: "/ws-a", expectedBackendUrl: "http://127.0.0.1:4001" },
  );
  assert.deepEqual(ok, { url: "http://127.0.0.1:4001", workspacePath: "/ws-a" });
  fixture.runtime.dispose();
});

test("startup retention push retries transient failures with bounded backoff until acknowledged", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const attempts: unknown[] = [];
  const fixture = createRuntimeFixture({
    retentionRetryDelaysMs: [5, 5, 5],
    retentionResponse: async (_port, init) => {
      attempts.push(init?.jsonBody);
      if (attempts.length === 1) throw new Error("ECONNREFUSED");
      if (attempts.length === 2) return new Response(null, { status: 503 });
      return new Response(null, { status: 200 });
    },
  });

  t.after(() => fixture.runtime.dispose());
  await fixture.openReady("/ws-retention-retry", 4010);
  await settle();
  assert.equal(attempts.length, 1);
  for (const expected of [2, 3]) {
    t.mock.timers.tick(4);
    await settle();
    assert.equal(attempts.length, expected - 1, "retry must wait for the full backoff");
    t.mock.timers.tick(1);
    await settle();
    assert.equal(attempts.length, expected);
  }
  t.mock.timers.tick(5);
  await settle();
  assert.equal(attempts.length, 3, "acknowledgement must stop further retries");
  assert.deepEqual(attempts[2], {
    version: 2,
    autoArchiveAfterDays: 7,
    autoArchiveActiveSessions: true,
    deleteArchivedAfterDays: 30,
  });
});

test("startup retention retry aborts cleanly when the sidecar exits", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let attempts = 0;
  const fixture = createRuntimeFixture({
    retentionRetryDelaysMs: [50, 50, 50],
    retentionResponse: async () => {
      attempts += 1;
      return new Response(null, { status: 503 });
    },
  });

  t.after(() => fixture.runtime.dispose());
  const proc = await fixture.openReady("/ws-retention-abort", 4011);
  await settle();
  assert.equal(attempts, 1);

  proc.emitExit(1);
  t.mock.timers.tick(120);
  await settle();
  assert.equal(attempts, 1, "aborted generation must stop retrying retention pushes");
});

test("runReady fences image creation with the ready sidecar's exact workspace identity", async () => {
  const desktopPath = "C:\\work\\repo";
  const sidecarIdentity = "\\\\?\\C:\\work\\repo";
  const fixture = createRuntimeFixture({
    workspaceResponse: async () => Response.json({
      ...makeWorkspace(desktopPath),
      workspaceIdentity: sidecarIdentity,
    }),
  });
  await fixture.openReady(desktopPath, 4001);

  const runOptions = {
    expectedWorkspaceIdentity: sidecarIdentity,
    expectedBackendUrl: "http://127.0.0.1:4001",
  };
  let dispatched = 0;
  const submit = async () => { dispatched += 1; };

  try {
    await fixture.runtime.runReady(submit, runOptions);
    await assert.rejects(
      fixture.runtime.runReady(submit, { ...runOptions, expectedWorkspaceIdentity: desktopPath }),
      StaleBackendGenerationError,
    );
    await assert.rejects(
      fixture.runtime.runReady(submit, { ...runOptions, expectedBackendUrl: "http://127.0.0.1:4002" }),
      StaleBackendGenerationError,
    );
    assert.equal(dispatched, 1);
  } finally {
    fixture.runtime.dispose();
  }
});

test("provider replay and applied restoration wait for durable settings recovery; explicit ready retry completes it", async () => {
  const directory = mkdtempSync(join(tmpdir(), "orkworks-provider-recovery-"));
  try {
    const primary = settingsPath(directory);
    writeSettings(directory, settingsWithPeonSelection(DEFAULT_SETTINGS, { provider: "ollama", model: "synthetic-old", ollamaBaseUrl: "http://127.0.0.1:11434" }));
    writeFileSync(primary + ".backup", readFileSync(primary));
    writeFileSync(primary, "bad-primary");
    const owner = createSettingsRecovery(directory);
    const candidate = owner.read();
    let fail = true;
    let failPush = true;
    let restored = 0;
    let revocations = 0;
    const revision = Array.from({length:16}, (_, i) => i === 6 ? 64 : i === 8 ? 128 : i);
    const fixture = createRuntimeFixture({
      initialSettings: candidate,
      providerBody: Promise.resolve({ providers: candidate.providers.providers.map(({id}) => ({ id, label:id })) }),
      prepareProviderSettings: async context => {
        await owner.recover(() => revokePeonBeforePreferenceChange(context, async (url, init) => {
          assert.equal(url, "http://127.0.0.1:4002/settings/privacy/authority");
          assert.equal(new Headers(init?.headers).get("x-orkworks-open-plan-token"), "token-1");
          assert.equal(readFileSync(primary, "utf8"), "bad-primary");
          if (init?.method === "POST") {
            revocations++;
            assert.deepEqual(JSON.parse(init.body as string), { action:"revokePeon", expectedRevision:null });
            if (fail) return new Response("", {status:409});
          }
          return new Response(JSON.stringify({state:"stored", dispatchIntegration:"active", revision: init?.method === "POST" ? revision : null, locallyDenied:false, grants:[]}));
        }), context.assertCurrent);
      },
      assertProviderSettingsRestored: owner.assertWritable,
      pushResponder: () => failPush ? new Response("", {status:503}) : new Response(JSON.stringify({ok:true})),
      onProviderSettingsRestored: () => { restored++; },
    });
    await fixture.openReady("/ws-recovery", 4002);
    await settle();
    assert.equal(revocations, 1);
    assert.equal(owner.pending(), true);
    assert.deepEqual(fixture.requests, []);
    assert.equal(restored, 0);
    assert.equal(fixture.runtime.getProviderSettingsRestorePending(), true);
    fail = false;
    await assert.rejects(fixture.runtime.retryProviderSettings(), /503/);
    assert.equal(revocations, 2);
    assert.equal(owner.pending(), false); // Durable denial and publication completed.
    assert.equal(fixture.runtime.getProviderSettingsRestorePending(), true); // Push did not.
    assert.equal(restored, 0);
    failPush = false;
    await fixture.runtime.retryProviderSettings();
    assert.equal(revocations, 2); // Ordinary primary retry must not revoke again.
    assert.equal(owner.pending(), false);
    assert.equal(fixture.runtime.getProviderSettingsRestorePending(), false);
    assert.deepEqual(fixture.requests, ["catalog", "push", "catalog", "push"]);
    assert.equal(restored, 1);
    assert.equal(owner.read().providers.peonSelection?.model, "synthetic-old");
    fixture.runtime.dispose();
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("catalog normalization cannot remove an established Peon selection before durable denial", async () => {
  const initial = settingsWithPeonSelection(DEFAULT_SETTINGS, { provider: "ollama", model: "synthetic-old", ollamaBaseUrl: "http://127.0.0.1:11434" });
  let fail = true;
  let restored = 0;
  const revision = Array.from({length:16}, (_, i) => i === 6 ? 64 : i === 8 ? 128 : i);
  const changedRevision = revision.map((v, i) => i === 0 ? 55 : v);
  const oldGrant = { grantRevision: revision, workspace:"/synthetic", purpose:"peon", provider:"ollama", model:"synthetic-old", endpoint:"http://127.0.0.1:11434", execution:"unknown", context:"peon_terminal", exclusions:[], disclosureVersion:1 };
  const unrelated = {...oldGrant, grantRevision:changedRevision, purpose:"taskmaster_manual", context:"workflow"};
  const fixture = createRuntimeFixture({
    initialSettings: initial,
    authorityFetch: async (_url, init) => {
      assert.equal(new Headers(init?.headers).get("x-orkworks-open-plan-token"), "token-1");
      if (init?.method === "POST") {
        assert.deepEqual(JSON.parse(init.body as string), { action:"revokePeon", expectedRevision:revision });
        assert.equal(fixture.writes.length, 0);
        if (fail) return new Response("", {status:409});
      }
      return new Response(JSON.stringify({state:"stored", dispatchIntegration:"active", revision: init?.method === "POST" ? changedRevision : revision, locallyDenied:false, grants: init?.method === "POST" ? [unrelated] : [oldGrant, unrelated]}));
    },
    onProviderSettingsRestored: () => restored++,
  });
  await fixture.openReady("/ws-catalog-changed", 4002);
  await settle();
  assert.deepEqual(fixture.requests, ["catalog", "authority:GET", "authority:POST"]);
  assert.equal(fixture.writes.length, 0);
  assert.equal(restored, 0);
  fail = false;
  await fixture.runtime.retryProviderSettings();
  assert.deepEqual(fixture.requests, ["catalog", "authority:GET", "authority:POST", "catalog", "authority:GET", "authority:POST", "push"]);
  assert.equal(fixture.writes.length, 1);
  assert.equal(fixture.settings().providers.peonSelection, null);
  assert.equal(restored, 1);
  fixture.runtime.dispose();
});

test("automatic provider replay and explicit retry both use the authority fence", async () => {
  let fenced = false;
  const events: string[] = [];
  const fixture = createRuntimeFixture({
    duringProviderSettingsRestore: async restore => {
      assert.equal(fenced, false);
      fenced = true;
      events.push("enter");
      try { await restore(); }
      finally { events.push("leave"); fenced = false; }
    },
    prepareProviderSettings: async () => {
      assert.equal(fenced, true);
      events.push("prepare");
    },
    pushResponder: () => {
      assert.equal(fenced, true);
      events.push("push");
      return Response.json({ ok: true });
    },
  });
  await fixture.openReady("/capture-restore", 4090);
  await settle();
  assert.deepEqual(events, ["enter", "prepare", "push", "leave"]);
  await fixture.runtime.retryProviderSettings();
  assert.deepEqual(events, ["enter", "prepare", "push", "leave", "enter", "prepare", "push", "leave"]);
  await fixture.runtime.quit();
});
