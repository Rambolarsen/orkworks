import test from "node:test";
import assert from "node:assert/strict";

import {
  createWorkspaceSessionController,
  type WorkspaceSessionControllerDeps,
} from "../src/workspaceSessionController.ts";
import type { SessionInfo, WorkspaceInfo } from "../src/api.ts";
import type { CreateSessionOptions } from "../src/harnessTypes.ts";
import type { PollScheduler } from "../src/sessionPolling.ts";
import { startWorkspaceUpdates } from "../src/workspaceUpdates.ts";
import { workspaceUpdateSignal } from "../src/workspaceUpdateSignals.ts";
import { ResumeSessionError, createSession as apiCreateSession } from "../src/api.ts";
import type { CreationReceiptOutcome } from "../src/creationDraftRecovery.ts";

function session(id: string, lifecycle: SessionInfo["lifecycle"] = "alive", status = "running"): SessionInfo {
  return {
    id,
    label: id,
    lifecycle,
    status,
    cwd: "/tmp",
    created_at: "2026-08-17T07:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
  };
}

function workspace(path: string, lastActiveSessionId: string | null = null): WorkspaceInfo {
  return {
    path,
    workspaceIdentity: path,
    repo_root: path,
    branch: "main",
    dirty: false,
    lastActiveSessionId,
    activeHarnessIds: [],
    activeHarnessRevision: 0,
    sessionReadProtocol: 1,
  };
}

function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (error: unknown) => void } {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function scheduler(): { scheduler: PollScheduler; callbacks: Array<() => void> } {
  const callbacks: Array<() => void> = [];
  return {
    callbacks,
    scheduler: {
      set(callback) {
        callbacks.push(callback);
        return callback;
      },
      clear() {},
    },
  };
}

function deps(overrides: Partial<WorkspaceSessionControllerDeps> = {}): WorkspaceSessionControllerDeps {
  return {
    getBackendUrl: async () => "http://backend",
    setWorkspace: async (_baseUrl, path) => workspace(path),
    listSessions: async () => [],
    negotiateTerminalColorMode: () => undefined,
    createSession: async (_baseUrl, _options) => session("created", "creating", "creating"),
    resumeSession: async (_baseUrl, id) => session(id),
    sessionAction: async () => {},
    setActiveWorkspaceSession: async () => {},
    pruneTerminals: () => {},
    disposeTerminal: () => {},
    ...overrides,
  };
}

test("a concurrent resume cannot drop a create waiting for terminal color capability", async () => {
  const capability = deferred<{ terminalColorMode: "light" }>();
  const negotiationStarted = deferred<undefined>();
  const options: Array<CreateSessionOptions | undefined> = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      negotiateTerminalColorMode: () => {
        negotiationStarted.resolve(undefined);
        return capability.promise;
      },
      createSession: async (_url, launch) => {
        options.push(launch);
        return session("created");
      },
    }),
  });
  const creating = controller.createSession({ harnessId: "fixture" });
  await negotiationStarted.promise;
  const resuming = controller.resumeSession("other");
  capability.resolve({ terminalColorMode: "light" });
  await Promise.all([creating, resuming]);
  assert.deepEqual(options, [{ harnessId: "fixture", terminalColorMode: "light" }]);
  controller.dispose();
});

test("only the newest create dispatches when terminal color discovery overlaps", async () => {
  const firstCapability = deferred<{ terminalColorMode: "light" }>();
  const firstStarted = deferred<undefined>();
  const launches: Array<CreateSessionOptions | undefined> = [];
  let discoveryCount = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      negotiateTerminalColorMode: () => {
        if (++discoveryCount > 1) return Promise.resolve({ terminalColorMode: "dark", terminalColorReplyVersion: 1 });
        firstStarted.resolve(undefined);
        return firstCapability.promise;
      },
      createSession: async (_url, launch) => {
        launches.push(launch);
        return session("created");
      },
    }),
  });
  const first = controller.createSession({ harnessId: "first" });
  await firstStarted.promise;
  assert.equal(await controller.createSession({ harnessId: "second" }), true);
  firstCapability.resolve({ terminalColorMode: "light" });
  assert.equal(await first, false);
  assert.deepEqual(launches, [{ harnessId: "second", terminalColorMode: "dark", terminalColorReplyVersion: 1 }]);
  controller.dispose();
});

test("a terminal color capability response cannot dispatch a create in a replacement workspace", async () => {
  const capability = deferred<{ terminalColorMode: "light" }>();
  const negotiationStarted = deferred<undefined>();
  const controller = createWorkspaceSessionController({
    deps: deps({
      negotiateTerminalColorMode: () => {
        negotiationStarted.resolve(undefined);
        return capability.promise;
      },
      createSession: async () => assert.fail("create used a stale workspace"),
    }),
  });
  await controller.openWorkspace("/first");
  const creating = controller.createSession({});
  await negotiationStarted.promise;
  await controller.openWorkspace("/second");
  capability.resolve({ terminalColorMode: "light" });
  assert.equal(await creating, false);
  controller.dispose();
});

test("the controller starts one polling loop only when explicitly enabled", async () => {
  const polling = scheduler();
  let lists = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({ listSessions: async () => { lists += 1; return []; } }),
    scheduler: polling.scheduler,
  });

  assert.equal(polling.callbacks.length, 0);
  controller.setPollingEnabled(true);
  await controller.refreshSessions();
  assert.equal(lists, 2);
  assert.equal(polling.callbacks.length, 1);
  controller.setPollingEnabled(true);
  assert.equal(polling.callbacks.length, 1);
  controller.dispose();
});

test("a poll response cannot make an in-flight foreground create stale", async () => {
  const pollList = deferred<SessionInfo[]>();
  const create = deferred<SessionInfo>();
  const active: Array<string | null> = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => pollList.promise,
      createSession: async () => create.promise,
    }),
    onActiveSession: (id) => active.push(id),
    scheduler: scheduler().scheduler,
  });
  const creating = controller.createSession({} satisfies CreateSessionOptions);
  await new Promise((resolve) => setImmediate(resolve));
  controller.setPollingEnabled(true);
  await new Promise((resolve) => setImmediate(resolve));
  pollList.resolve([]);
  await new Promise((resolve) => setImmediate(resolve));
  create.resolve(session("created", "creating", "creating"));
  await creating;
  assert.deepEqual(active, ["created"]);
  controller.dispose();
});

test("a list started during creation cannot remove the new card or prune its terminal", async () => {
  const response = deferred<SessionInfo>();
  const oldList = deferred<SessionInfo[]>();
  const snapshots: string[][] = [];
  const pruned: string[][] = [];
  const errors: string[] = [];
  let serverRows = [session("existing")];
  let listPending = false;
  const controller = createWorkspaceSessionController({
    deps: deps({
      createSession: () => response.promise,
      listSessions: () => listPending ? oldList.promise : Promise.resolve(serverRows),
      pruneTerminals: ids => pruned.push([...ids]),
    }),
    onSessions: rows => snapshots.push(rows.map(row => row.id)),
    onError: error => errors.push(error.key),
    scheduler: scheduler().scheduler,
  });
  await controller.refreshSessions();
  const creating = controller.createSession({});
  listPending = true;
  const staleRefresh = controller.refreshSessions();
  await new Promise(resolve => setImmediate(resolve));
  response.resolve(session("created", "creating", "creating"));
  assert.equal(await creating, true);
  assert.deepEqual(new Set(snapshots.at(-1)), new Set(["existing", "created"]));
  const published = snapshots.length;
  const pruneCalls = pruned.length;

  oldList.resolve([session("existing")]);
  await staleRefresh;
  assert.equal(snapshots.length, published, "a pre-create snapshot must not erase the new card");
  assert.equal(pruned.length, pruneCalls, "a pre-create snapshot must not detach the new terminal");

  listPending = false;
  serverRows = [session("existing"), session("created", "dead", "error")];
  await controller.refreshSessions();
  assert.deepEqual(new Set(snapshots.at(-1)), new Set(["existing", "created"]));
  assert.deepEqual(errors, ["create"], "the stale list must not lose startup failure tracking");
  serverRows = [session("existing")];
  await controller.refreshSessions();
  assert.deepEqual(snapshots.at(-1), ["existing"], "a fresh authoritative removal still applies");
  controller.dispose();
});

for (const status of ["running", "error"] as const) {
  test(`a late create receipt preserves the observed ${status} row`, async () => {
    const released = deferred<SessionInfo>();
    const started = deferred<void>();
    const observed: SessionInfo = status === "running"
      ? { ...session("created"), label: "Current title" }
      : {
        ...session("created", "dead", "error"),
        startupFailure: { code: "process_spawn_failed", operation: "launch", occurredAt: "2026-11-07T12:00:00.000Z" },
      };
    const errors: string[] = [];
    const selected: Array<string | null> = [];
    let rows: readonly SessionInfo[] = [];
    const controller = createWorkspaceSessionController({
      deps: deps({
        createSession: () => {
          started.resolve();
          return released.promise;
        },
        listSessions: async () => [observed],
      }),
      onSessions: next => { rows = next; },
      onError: error => errors.push(error.message),
      onActiveSession: id => selected.push(id),
    });

    const creating = controller.createSession({});
    await started.promise;
    await controller.refreshSessions();
    assert.deepEqual(rows, [observed]);
    assert.deepEqual(errors, [], "the create receipt has not arrived");

    released.resolve(session("created", "creating", "creating"));
    assert.equal(await creating, true);
    assert.deepEqual(rows, [observed], "the pre-spawn receipt cannot replace the observed row");
    assert.deepEqual(selected, ["created"], "the current composer can still select the result");
    const expectedErrors = status === "error"
      ? ["Could not start the coding tool. Check its configured executable and working directory, then retry."]
      : [];
    assert.deepEqual(errors, expectedErrors);
    await controller.refreshSessions();
    assert.deepEqual(errors, expectedErrors, "repeated snapshots cannot report the failure again");
    controller.dispose();
  });
}

test("publishes a newly created session alongside the current snapshot before the next poll", async () => {
  let listCalls = 0;
  const snapshots: string[][] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => {
        listCalls += 1;
        return [session("existing")];
      },
      createSession: async () => session("created", "creating", "creating"),
    }),
    onSessions: (next) => snapshots.push(next.map((item) => item.id)),
    scheduler: scheduler().scheduler,
  });

  await controller.refreshSessions();
  snapshots.length = 0;

  assert.equal(await controller.createSession({} satisfies CreateSessionOptions), true);

  assert.equal(listCalls, 1);
  assert.deepEqual(snapshots.map((ids) => ids.sort()), [["created", "existing"]]);
  controller.dispose();
});

test("a stale workspace response cannot publish callbacks", async () => {
  const first = deferred<WorkspaceInfo>();
  const second = deferred<WorkspaceInfo>();
  const published: string[] = [];
  let calls = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      setWorkspace: async () => ++calls === 1 ? first.promise : second.promise,
      listSessions: async () => [session("live")],
    }),
    onWorkspace: (info) => published.push(info.path),
  });

  const old = controller.openWorkspace("old");
  const next = controller.openWorkspace("new");
  second.resolve(workspace("new"));
  await next;
  first.resolve(workspace("old"));
  await old;
  assert.deepEqual(published, ["new"]);
  controller.dispose();
});

test("dispose makes late workspace and poll work no-ops", async () => {
  const pending = deferred<WorkspaceInfo>();
  const snapshots: SessionInfo[][] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ setWorkspace: async () => pending.promise }),
    onSessions: (next) => snapshots.push([...next]),
  });
  const operation = controller.openWorkspace("workspace");
  controller.dispose();
  pending.resolve(workspace("workspace"));
  await operation;
  assert.deepEqual(snapshots, []);
});

test("disposal stops an enabled poll and rejects its late response", async () => {
  const pending = deferred<SessionInfo[]>();
  const polling = scheduler();
  const snapshots: SessionInfo[][] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ listSessions: async () => pending.promise }),
    scheduler: polling.scheduler,
    onSessions: (next) => snapshots.push([...next]),
  });
  controller.setPollingEnabled(true);
  controller.dispose();
  pending.resolve([session("late")]);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(snapshots, []);
  assert.equal(polling.callbacks.length, 0);
});

test("disabling and re-enabling polling rejects the old in-flight response", async () => {
  const oldList = deferred<SessionInfo[]>();
  const newList = deferred<SessionInfo[]>();
  const polling = scheduler();
  let calls = 0;
  const snapshots: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => ++calls === 1 ? oldList.promise : newList.promise,
    }),
    scheduler: polling.scheduler,
    onSessions: (next) => snapshots.push(next.map((item) => item.id).join(",")),
  });

  controller.setPollingEnabled(true);
  await new Promise((resolve) => setImmediate(resolve));
  controller.setPollingEnabled(false);
  controller.setPollingEnabled(true);
  await new Promise((resolve) => setImmediate(resolve));

  oldList.resolve([session("old")]);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(snapshots, []);

  newList.resolve([session("new")]);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(snapshots, ["new"]);
  controller.dispose();
});

test("only the exact tracked creating id reaching error reports a create error", async () => {
  const errors: string[] = [];
  let polled: SessionInfo[] = [session("tracked", "creating", "creating"), session("other")];
  const controller = createWorkspaceSessionController({
    deps: deps({ listSessions: async () => polled, createSession: async () => session("tracked", "creating", "creating") }),
    onError: (error) => errors.push(error.message),
  });
  await controller.createSession({} satisfies CreateSessionOptions);
  await controller.refreshSessions();
  assert.deepEqual(errors, []);
  polled = [session("tracked", "dead", "error"), session("other", "dead", "error")];
  await controller.refreshSessions();
  assert.deepEqual(errors, ["Couldn't start a new session."]);
  controller.dispose();
});

test("a tracked startup failure uses its catalog toast once", async () => {
  const errors: string[] = [];
  let rows = [session("tracked", "creating", "creating")];
  const controller = createWorkspaceSessionController({
    deps: deps({
      createSession: async () => rows[0],
      listSessions: async () => rows,
    }),
    onError: error => errors.push(error.message),
  });
  await controller.createSession({});
  rows = [{
    ...session("tracked", "dead", "error"),
    startupFailure: { code: "process_spawn_failed", operation: "launch", occurredAt: "2026-11-07T12:00:00.000Z" },
  }];
  await controller.refreshSessions();
  await controller.refreshSessions();
  assert.deepEqual(errors, ["Could not start the coding tool. Check its configured executable and working directory, then retry."]);
  controller.dispose();
});

test("a diagnostic in the ending transition is toasted once before repeated error rows", async () => {
  const errors: string[] = [];
  let rows = [session("tracked", "creating", "creating")];
  const diagnostic = { code: "process_spawn_failed" as const, operation: "launch" as const, occurredAt: "2026-11-07T12:00:00.000Z" };
  const controller = createWorkspaceSessionController({
    deps: deps({
      createSession: async () => rows[0],
      listSessions: async () => rows,
    }),
    onError: error => errors.push(error.message),
  });
  await controller.createSession({});
  rows = [{ ...session("tracked", "alive", "running"), lifecyclePhase: "ending", startupFailure: diagnostic }];
  await controller.refreshSessions();
  rows = [{ ...session("tracked", "dead", "error"), lifecyclePhase: "ended", startupFailure: diagnostic }];
  await controller.refreshSessions();
  await controller.refreshSessions();
  assert.deepEqual(errors, ["Could not start the coding tool. Check its configured executable and working directory, then retry."]);
  controller.dispose();
});

test("a failed resume refreshes and publishes the authoritative diagnostic row", async () => {
  const errors: string[] = [];
  const snapshots: SessionInfo[][] = [];
  const diagnostic = { code: "codex_help_timeout" as const, operation: "resume" as const, occurredAt: "2026-11-07T12:00:00.000Z" };
  const controller = createWorkspaceSessionController({
    deps: deps({
      resumeSession: async () => { throw new ResumeSessionError("The Codex session isolation check timed out. Check that the configured executable responds to --help, then retry.", diagnostic); },
      listSessions: async () => [{ ...session("resume-me", "dead", "error"), startupFailure: diagnostic }],
    }),
    onError: error => errors.push(error.message),
    onSessions: rows => snapshots.push([...rows]),
  });
  await controller.resumeSession("resume-me");
  assert.equal(errors[0], "The Codex session isolation check timed out. Check that the configured executable responds to --help, then retry.");
  assert.equal(snapshots.at(-1)?.[0].startupFailure?.code, "codex_help_timeout");
  controller.dispose();
});

test("restores a matching live last active session after the refreshed snapshot", async () => {
  const active: Array<string | null> = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setWorkspace: async () => workspace("workspace", "remembered"),
      listSessions: async () => [session("remembered")],
    }),
    onActiveSession: (id) => active.push(id),
  });
  await controller.openWorkspace("workspace");
  assert.deepEqual(active, [null, "remembered"]);
  controller.dispose();
});

test("does not restore a matching dead last active session", async () => {
  const active: Array<string | null> = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setWorkspace: async () => workspace("workspace", "remembered"),
      listSessions: async () => [session("remembered", "dead", "ended")],
    }),
    onActiveSession: (id) => active.push(id),
  });
  await controller.openWorkspace("workspace");
  assert.deepEqual(active, [null]);
  controller.dispose();
});

test("adopts the restored workspace before polling after a failed switch and retry", async () => {
  let currentWorkspace: WorkspaceInfo | null = workspace("old");
  const observedByList: Array<string | null> = [];
  const published: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setWorkspace: async () => { throw new Error("replacement sidecar failed"); },
      listSessions: async () => {
        observedByList.push(currentWorkspace?.path ?? null);
        return [];
      },
    }),
    onWorkspace: (info) => {
      currentWorkspace = info;
      published.push(info.path);
    },
  });

  await controller.openWorkspace("new");
  assert.equal(currentWorkspace?.path, "old");

  await controller.adoptRestoredWorkspace(workspace("new"));

  assert.deepEqual(published, ["new"]);
  assert.deepEqual(observedByList, ["new"]);
  assert.equal(currentWorkspace?.path, "new");
  controller.dispose();
});

test("the delete action disposes and deliberately clears the active session before publishing the refreshed snapshot", async () => {
  const events: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => [],
      disposeTerminal: id => events.push(`dispose:${id}`),
    }),
    onActiveSession: (id, cause) => events.push(`active:${id}${cause?.deliberate ? ":deliberate" : ""}`),
    onSessions: () => events.push("sessions"),
  });
  controller.selectSession("active");
  events.length = 0;
  await controller.sessionAction("active", "delete", "captured-token");
  assert.deepEqual(events, ["dispose:active", "active:null:deliberate", "sessions"]);
  controller.dispose();
});

test("a Delete receipt removes its row before a failed refresh and preserves newer selection", async () => {
  const target = { ...session("target", "dead", "ended"), sessionState: "closed" as const };
  const initialRows = [target, session("other")];
  const receipt = deferred<void>();
  const oldRead = deferred<SessionInfo[]>();
  const refresh = deferred<SessionInfo[]>();
  const refreshStarted = deferred<void>();
  const disposed: string[] = [];
  const selections: Array<string | null> = [];
  let rows: readonly SessionInfo[] = [];
  let listCalls = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      sessionAction: () => receipt.promise,
      listSessions: async () => {
        if (++listCalls === 1) return initialRows;
        if (listCalls === 2) return oldRead.promise;
        refreshStarted.resolve();
        return refresh.promise;
      },
      disposeTerminal: id => disposed.push(id),
    }),
    onSessions: list => { rows = list; },
    onActiveSession: id => selections.push(id),
  });

  await controller.refreshSessions();
  controller.selectSession("target");
  const deleting = controller.sessionAction("target", "delete", "token");
  const stale = controller.refreshSessions();
  controller.selectSession("other");
  receipt.resolve();
  await refreshStarted.promise;
  const beforeRefresh = rows.map(row => row.id);
  refresh.reject(new Error("list unavailable"));
  await deleting;
  oldRead.resolve(initialRows);
  await stale;

  assert.deepEqual(beforeRefresh, ["other"], "the receipt removes the row without waiting for a list");
  assert.deepEqual(rows.map(row => row.id), ["other"], "a stale list cannot restore the deleted row");
  assert.deepEqual(disposed, ["target"]);
  assert.deepEqual(selections, ["target", "other"]);
  controller.dispose();
});

test("polling prunes terminal attachments before publishing the snapshot", async () => {
  const events: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => [session("live"), session("dead", "dead", "error")],
      pruneTerminals: (ids) => events.push(`prune:${[...ids].join(",")}`),
    }),
    onSessions: () => events.push("sessions"),
  });
  await controller.refreshSessions();
  assert.deepEqual(events, ["prune:live", "sessions"]);
  controller.dispose();
});

test("workspace transitions reject session admissions and foreground submission", async () => {
  let creates = 0;
  let resumes = 0;
  let foregroundSubmissions = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      createSession: async () => {
        creates += 1;
        return session("created", "creating", "creating");
      },
      resumeSession: async (_baseUrl, id) => {
        resumes += 1;
        return session(id);
      },
      setActiveWorkspaceSession: async () => {
        foregroundSubmissions += 1;
      },
    }),
  });

  controller.setAdmissionEnabled(false);

  await assert.rejects(controller.createSession({} satisfies CreateSessionOptions), /workspace transition/i);
  await assert.rejects(controller.resumeSession("remembered"), /workspace transition/i);
  await assert.rejects(controller.submitActiveSession("active"), /workspace transition/i);
  assert.equal(controller.selectSession("active"), false);
  assert.equal(creates, 0);
  assert.equal(resumes, 0);
  assert.equal(foregroundSubmissions, 0);
  controller.dispose();
});

for (const invalidation of ["admission", "workspace", "dispose"] as const) {
  test(`creation does not dispatch after ${invalidation} changes during backend lookup`, async () => {
    const backend = deferred<string>();
    const requests: CreateSessionOptions[] = [];
    const snapshots: string[][] = [];
    const errors: string[] = [];
    let delayBackend = true;
    const controller = createWorkspaceSessionController({
      deps: deps({
        getBackendUrl: () => delayBackend ? backend.promise : Promise.resolve("http://replacement"),
        createSession: async (_url, options) => {
          requests.push(options ?? {});
          return session("unexpected", "creating", "creating");
        },
      }),
      onSessions: rows => snapshots.push(rows.map(row => row.id)),
      onError: error => errors.push(error.key),
      scheduler: scheduler().scheduler,
    });
    const pending = controller.createSession({ harnessId: "codex", initialPrompt: "original task" });
    delayBackend = false;
    if (invalidation === "admission") {
      controller.setAdmissionEnabled(false);
      controller.setAdmissionEnabled(true);
    } else if (invalidation === "workspace") {
      await controller.adoptRestoredWorkspace(workspace("/replacement"));
    } else {
      controller.dispose();
    }
    const published = snapshots.length;
    backend.resolve("http://replacement");

    assert.equal(await pending, false);
    assert.deepEqual(requests, [], "an invalidated creation must not reach either backend");
    assert.equal(snapshots.length, published, "stale creation must not publish a session");
    assert.deepEqual(errors, [], "a stale operation must not report an error in the new context");
    controller.dispose();
  });
}

for (const result of ["accepted", "workspace-unavailable", "unknown", "invalid-receipt"] as const) {
  test(`creation recovery observes ${result} after workspace invalidation without publishing stale state`, async (t) => {
    const reply = deferred<Response>();
    const sent = deferred<void>();
    const outcomes: CreationReceiptOutcome[] = [];
    const selected: Array<string | null> = [];
    const snapshots: string[][] = [];
    t.mock.method(globalThis, "fetch", async (_url: string, init?: RequestInit) => {
      assert.equal(init?.method, "POST");
      sent.resolve();
      return reply.promise;
    });
    const controller = createWorkspaceSessionController({
      deps: deps({ createSession: apiCreateSession }),
      onActiveSession: id => selected.push(id),
      onSessions: rows => snapshots.push(rows.map(row => row.id)),
    });
    const pending = controller.createSession({ initialPrompt: "Original draft" }, () => true, outcome => outcomes.push(outcome));
    await sent.promise;
    assert.deepEqual(outcomes, ["unconfirmed"]);
    controller.setAdmissionEnabled(false);
    if (result === "accepted") reply.resolve(Response.json(session("late")));
    else if (result === "workspace-unavailable") reply.resolve(new Response(null, { status: 409 }));
    else if (result === "invalid-receipt") reply.resolve(Response.json({}));
    else reply.reject(new Error("network lost"));
    assert.equal(await pending, false);
    assert.deepEqual(outcomes, result === "accepted" || result === "workspace-unavailable" ? ["unconfirmed", result] : ["unconfirmed"]);
    assert.deepEqual(selected, []);
    assert.deepEqual(snapshots, []);
    controller.dispose();
  });
}

test("malformed current creation receipts keep recovery unconfirmed and publish no session", async (t) => {
  const outcomes: CreationReceiptOutcome[] = [];
  const selected: Array<string | null> = [];
  const snapshots: string[][] = [];
  let receipt: unknown = {};
  t.mock.method(globalThis, "fetch", async () => Response.json(receipt));
  const controller = createWorkspaceSessionController({
    deps: deps({ createSession: apiCreateSession }),
    onActiveSession: id => selected.push(id),
    onSessions: rows => snapshots.push(rows.map(row => row.id)),
  });
  for (const value of [{}, { id: " " }]) {
    receipt = value;
    await assert.rejects(controller.createSession({ initialPrompt: "Keep draft" }, () => true, outcome => outcomes.push(outcome)), /Couldn't start a new session/);
  }
  assert.deepEqual(outcomes, ["unconfirmed", "unconfirmed"]);
  assert.deepEqual(selected, []);
  assert.deepEqual(snapshots, []);
  controller.dispose();
});

test("recovery does not classify a creation invalidated before dispatch as unconfirmed", async () => {
  const backend = deferred<string>();
  const outcomes: CreationReceiptOutcome[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ getBackendUrl: () => backend.promise, createSession: async () => assert.fail("stale request dispatched") }),
  });
  const pending = controller.createSession({ initialPrompt: "Draft" }, () => true, outcome => outcomes.push(outcome));
  controller.setAdmissionEnabled(false);
  backend.resolve("http://backend");
  assert.equal(await pending, false);
  assert.deepEqual(outcomes, []);
  controller.dispose();
});

test("disabling admission invalidates an in-flight create", async () => {
  const create = deferred<SessionInfo>();
  const active: Array<string | null> = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ createSession: async () => create.promise }),
    onActiveSession: (id) => active.push(id),
  });

  controller.setAdmissionEnabled(true);
  const pending = controller.createSession({} satisfies CreateSessionOptions);
  controller.setAdmissionEnabled(false);
  create.resolve(session("late", "creating", "creating"));
  await pending;

  assert.deepEqual(active, []);
  controller.dispose();
});

test("active-session writes commit in renderer selection order", async () => {
  const started = deferred<void>();
  const releaseOlder = deferred<void>();
  const writes: string[] = [];
  let remembered: string | null = null;
  const controller = createWorkspaceSessionController({
    deps: deps({
      setActiveWorkspaceSession: async (_baseUrl, id) => {
        writes.push(id);
        if (id === "one") {
          started.resolve();
          await releaseOlder.promise;
        }
        remembered = id;
      },
    }),
  });

  const older = controller.submitActiveSession("one");
  await started.promise;
  const newer = controller.submitActiveSession("two");
  await new Promise(resolve => setImmediate(resolve));
  releaseOlder.resolve();
  assert.deepEqual(await Promise.all([older, newer]), [true, true]);
  assert.deepEqual(writes, ["one", "two"]);
  assert.equal(remembered, "two");
  controller.dispose();
});

test("background active-session saves skip superseded queued selections without skipping explicit submissions", async () => {
  const started = deferred<void>();
  const release = deferred<void>();
  const writes: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setActiveWorkspaceSession: async (_baseUrl, id) => {
        writes.push(id);
        if (id === "one") {
          started.resolve();
          await release.promise;
        }
      },
    }),
  });

  controller.selectSession("one");
  const inFlight = controller.rememberActiveSession("one");
  await started.promise;
  controller.selectSession("two");
  const obsolete = controller.rememberActiveSession("two");
  const explicit = controller.submitActiveSession("handoff", controller.captureAdmission());
  controller.selectSession("three");
  const latest = controller.rememberActiveSession("three");
  controller.selectSession("three"); // React selection ID is unchanged, so no new background effect.
  assert.equal(await controller.rememberActiveSession("two"), false, "a stale effect cannot replace the current save");
  assert.deepEqual(writes, ["one"]);
  release.resolve();
  assert.deepEqual(await Promise.all([inFlight, obsolete, explicit, latest]), [true, false, true, true]);
  assert.deepEqual(writes, ["one", "handoff", "three"]);
  controller.dispose();
});

test("background active-session saves recheck selection after backend lookup", async () => {
  const lookupStarted = deferred<void>();
  const backend = deferred<string>();
  const writes: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      getBackendUrl: () => {
        lookupStarted.resolve();
        return backend.promise;
      },
      setActiveWorkspaceSession: async (_baseUrl, id) => { writes.push(id); },
    }),
  });

  controller.selectSession("one");
  const obsolete = controller.rememberActiveSession("one");
  await lookupStarted.promise;
  controller.selectSession("two");
  const latest = controller.rememberActiveSession("two");
  backend.resolve("http://127.0.0.1:1234");
  assert.deepEqual(await Promise.all([obsolete, latest]), [false, true]);
  assert.deepEqual(writes, ["two"]);
  controller.dispose();
});

test("a failed active-session write releases the next selection", async () => {
  const started = deferred<void>();
  const blocked = deferred<void>();
  const writes: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setActiveWorkspaceSession: async (_baseUrl, id) => {
        writes.push(id);
        if (id === "one") {
          started.resolve();
          await blocked.promise;
        }
      },
    }),
  });
  const older = assert.rejects(controller.submitActiveSession("one"), /could not save/);
  await started.promise;
  const newer = controller.submitActiveSession("two");
  blocked.reject(new Error("could not save"));
  await older;
  assert.equal(await newer, true);
  assert.deepEqual(writes, ["one", "two"]);
  controller.dispose();
});

test("workspace replacement retires queued active-session writes", async () => {
  const started = deferred<void>();
  const releaseOld = deferred<void>();
  const writes: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      setActiveWorkspaceSession: async (_baseUrl, id) => {
        writes.push(id);
        if (id === "old") {
          started.resolve();
          await releaseOld.promise;
        }
      },
    }),
  });
  await controller.adoptRestoredWorkspace(workspace("/old"));
  const inFlight = controller.submitActiveSession("old");
  await started.promise;
  const queued = controller.submitActiveSession("queued");
  await new Promise(resolve => setImmediate(resolve));
  await controller.adoptRestoredWorkspace(workspace("/new"));
  const current = controller.submitActiveSession("current");
  await new Promise(resolve => setImmediate(resolve));
  const writesWhileOldWasSettling = [...writes];
  releaseOld.resolve();
  assert.equal(await current, true);
  assert.deepEqual(await Promise.all([inFlight, queued]), [false, false]);
  assert.deepEqual(writesWhileOldWasSettling, ["old", "current"]);
  assert.deepEqual(writes, ["old", "current"]);
  controller.dispose();
});

test("foreground session submission returns stale after admission closes during the write", async () => {
  const submission = deferred<void>();
  const controller = createWorkspaceSessionController({
    deps: deps({ setActiveWorkspaceSession: async () => submission.promise }),
  });

  const admission = controller.captureAdmission();
  assert.notEqual(admission, null);
  const handoff = controller.submitActiveSession("active", admission!);
  controller.setAdmissionEnabled(false);
  submission.resolve();

  assert.equal(await handoff, false);
  controller.dispose();
});

test("text launch rejection messages offer safe retries for effort and workspace conflicts", async (t) => {
  const requests: Array<CreateSessionOptions> = [];
  let status = 400;
  t.mock.method(globalThis, "fetch", async (input: string, init?: RequestInit) => {
    assert.equal(input, "http://backend/sessions");
    assert.equal(init?.method, "POST");
    requests.push(JSON.parse(String(init?.body)));
    return new Response("Backend-only diagnostic", { status });
  });
  const draft = { harnessId: "codex", model: "fixture-model", initialPrompt: "Keep my draft" };
  for (const [responseStatus, options, message] of [
    [400, { ...draft, reasoningEffort: "high" }, "Couldn't start a new session. Try selecting tool default effort."],
    [400, draft, "Couldn't start a new session."],
    [500, { ...draft, reasoningEffort: "high" }, "Couldn't start a new session."],
    [409, draft, "Couldn't start a new session. Check that the intended workspace is open and try again."],
    [409, { ...draft, reasoningEffort: "high" }, "Couldn't start a new session. Check that the intended workspace is open and try again."],
  ] as const) {
    status = responseStatus;
    const errors: string[] = [];
    const controller = createWorkspaceSessionController({
      deps: { getBackendUrl: async () => "http://backend" },
      onError: error => errors.push(error.message),
      scheduler: scheduler().scheduler,
    });
    await assert.rejects(controller.createSession(options), { message });
    assert.deepEqual(requests.at(-1), options);
    assert.deepEqual(errors, []);
    controller.dispose();
  }
  assert.equal(requests.length, 5);
});

test("image and worktree launch rejections keep their inline details", async () => {
  const errors: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ createSession: async () => { throw new Error("Launch details"); } }),
    onError: error => errors.push(error.message),
    scheduler: scheduler().scheduler,
  });
  for (const options of [
    { initialImages: [{ name: "fixture.png", mimeType: "image/png", dataBase64: "aA==" }] },
    { worktreeMode: "new" },
  ] satisfies CreateSessionOptions[]) {
    await assert.rejects(controller.createSession(options), { message: "Launch details" });
  }
  assert.deepEqual(errors, []);
  controller.dispose();
});

test("leaving creation keeps the created session in history without changing the current selection", async () => {
  const response = deferred<SessionInfo>();
  const selected: Array<string | null> = [];
  const snapshots: string[][] = [];
  let stillCreating = true;
  const controller = createWorkspaceSessionController({
    deps: deps({ createSession: () => response.promise }),
    onActiveSession: id => selected.push(id),
    onSessions: sessions => snapshots.push(sessions.map(session => session.id)),
    scheduler: scheduler().scheduler,
  });
  const creating = controller.createSession({}, () => stillCreating);
  controller.selectSession("existing");
  stillCreating = false;
  response.resolve(session("created"));
  assert.equal(await creating, true);
  assert.deepEqual(selected, ["existing"]);
  assert.deepEqual(snapshots, [["created"]]);
  controller.dispose();
});


test("session source availability follows successful polls, failures, and admission loss", async () => {
  const statuses: string[] = [];
  let fail = false;
  const controller = createWorkspaceSessionController({
    deps: deps({listSessions: async () => { if (fail) throw new Error("offline"); return []; }}),
    onSessionSourceStatus: status => statuses.push(status),
  });
  await controller.refreshSessions();
  fail = true;
  await controller.refreshSessions();
  fail = false;
  await controller.refreshSessions();
  controller.setAdmissionEnabled(false);
  assert.deepEqual(statuses, ["ready", "unavailable", "ready", "unavailable"]);
  controller.dispose();
});

test("archive refreshes exact-row state without disposing or selecting a terminal", async () => {
  const active: Array<string | null> = [];
  const disposed: string[] = [];
  const calls: unknown[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      sessionAction: async (...args) => { calls.push(args); },
      listSessions: async () => [{ ...session("one", "dead", "ended"), sessionState: "archived", sessionActionToken: "new" }],
      disposeTerminal: id => disposed.push(id),
    }),
    onActiveSession: id => active.push(id),
  });
  controller.selectSession("one");
  await controller.sessionAction("one", "archive", "captured");
  assert.deepEqual(calls, [["http://backend", "one", "archive", "captured"]]);
  assert.deepEqual(disposed, []);
  assert.deepEqual(active, ["one"]);
  controller.dispose();
});

test("an old workspace action cannot clear a new workspace selection", async () => {
  const operation = deferred<void>();
  const active: Array<string | null> = [];
  const disposed: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ sessionAction: async () => operation.promise, disposeTerminal: id => disposed.push(id) }),
    onActiveSession: id => active.push(id),
  });
  controller.selectSession("one");
  const deleting = controller.sessionAction("one", "delete", "captured");
  await new Promise(resolve => setImmediate(resolve));
  await controller.openWorkspace("/new");
  controller.selectSession("one");
  operation.resolve();
  await deleting;
  assert.equal(active.at(-1), "one");
  assert.deepEqual(disposed, []);
  controller.dispose();
});


test("failed Delete reconciles a removed row while preserving the cleanup error", async () => {
  const active: Array<string | null> = [];
  const disposed: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      sessionAction: async () => { throw new Error("Recommendation cleanup failed"); },
      listSessions: async () => [],
      disposeTerminal: id => disposed.push(id),
    }),
    onActiveSession: id => active.push(id),
  });
  controller.selectSession("one");
  await assert.rejects(controller.sessionAction("one", "delete", "token"), /Recommendation cleanup failed/);
  assert.deepEqual(active, ["one", null]);
  assert.deepEqual(disposed, ["one"]);
  controller.dispose();
});

test("failed Delete keeps a retained row and any newer selection", async () => {
  const active: Array<string | null> = [];
  const disposed: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ sessionAction: async () => { throw new Error("Close is still finishing"); },
      listSessions: async () => [session("one")], disposeTerminal: id => disposed.push(id) }),
    onActiveSession: id => active.push(id),
  });
  controller.selectSession("other");
  await assert.rejects(controller.sessionAction("one", "delete", "token"), /Close is still finishing/);
  assert.deepEqual(active, ["other"]);
  assert.deepEqual(disposed, []);
  controller.dispose();
});


test("partial Delete preserves selection changed while the request was pending", async () => {
  const operation = deferred<void>();
  const active: Array<string | null> = [];
  const disposed: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({ sessionAction: async () => operation.promise,
      listSessions: async () => [session("other")], disposeTerminal: id => disposed.push(id) }),
    onActiveSession: id => active.push(id),
  });
  controller.selectSession("one");
  const deleting = controller.sessionAction("one", "delete", "token");
  await new Promise(resolve => setImmediate(resolve));
  controller.selectSession("other");
  operation.reject(new Error("Recommendation cleanup failed"));
  await assert.rejects(deleting, /Recommendation cleanup failed/);
  assert.deepEqual(active, ["one", "other"]);
  assert.deepEqual(disposed, ["one"]);
  controller.dispose();
});

for (const pending of ["create", "resume"] as const) {
  for (const action of ["archive", "delete"] as const) {
    test(`row ${action} fences a pending ${pending} response already exposed by polling`, async () => {
      const response = deferred<SessionInfo>();
      const original = { ...session("one"), sessionState: "active" as const, sessionActionToken: "active-token" };
      const archived = { ...session("one", "dead", "ended"), sessionState: "archived" as const, sessionActionToken: "archived-token" };
      let serverRows: SessionInfo[] = [original, session("other")];
      let latest: readonly SessionInfo[] = [];
      const active: Array<string | null> = [];
      const controller = createWorkspaceSessionController({
        deps: deps({
          createSession: () => response.promise,
          resumeSession: () => response.promise,
          listSessions: async () => serverRows,
          sessionAction: async () => { serverRows = action === "delete" ? [session("other")] : [archived, session("other")]; },
        }),
        onSessions: rows => { latest = rows; },
        onActiveSession: id => active.push(id),
        scheduler: scheduler().scheduler,
      });
      const operation = pending === "create" ? controller.createSession({}) : controller.resumeSession("one");
      await new Promise(resolve => setImmediate(resolve));
      await controller.refreshSessions();
      controller.selectSession("other");
      await controller.sessionAction("one", action, "active-token");
      active.length = 0;
      response.resolve(original);
      await operation;
      assert.deepEqual(active, [], "the older completion must not select its row");
      assert.equal(latest.find(row => row.id === "one")?.sessionState, action === "delete" ? undefined : "archived");
      controller.dispose();
    });
  }
}

test("pruning excludes archived stale runtime rows and restoration does not select them", async () => {
  const kept: string[][] = [];
  const active: Array<string|null> = [];
  const rows = [{...session("saved"),sessionState:"archived" as const}, session("live")];
  const controller = createWorkspaceSessionController({
    deps:deps({listSessions:async()=>rows,pruneTerminals:ids=>kept.push([...ids])}),
    onActiveSession:id=>active.push(id),
  });
  await controller.adoptRestoredWorkspace(workspace("/same", "saved"));
  assert.deepEqual(kept, [["live"]]);
  assert.deepEqual(active, [null]);
  controller.dispose();
});

for (const outcome of ["success","error"] as const) {
  for (const changedSelection of [false,true]) {
    test(`Restore ${outcome} reconciles retention removal with changed selection=${changedSelection}`, async () => {
      const refreshed = deferred<SessionInfo[]>();
      const active: Array<string|null> = [];
      const disposed: string[] = [];
      const controller = createWorkspaceSessionController({
        deps:deps({
          sessionAction:async()=>{if(outcome==="error")throw new Error("state save failed");},
          listSessions:()=>refreshed.promise,
          disposeTerminal:id=>disposed.push(id),
        }),
        onActiveSession:id=>active.push(id),
      });
      controller.selectSession("one");
      const restoring = controller.sessionAction("one","restore","token");
      const settled = outcome==="error" ? assert.rejects(restoring,/state save failed/) : restoring;
      await new Promise(resolve=>setImmediate(resolve));
      if(changedSelection) controller.selectSession("other");
      refreshed.resolve([session("other")]);
      await settled;
      assert.deepEqual(disposed, ["one"]);
      assert.deepEqual(active, changedSelection ? ["one","other"] : ["one",null]);
      controller.dispose();
    });
  }
}

test("Restore makes no missing-row inference from an unavailable refresh", async () => {
  const active: Array<string|null> = [];
  const disposed: string[] = [];
  const controller=createWorkspaceSessionController({
    deps:deps({listSessions:async()=>{throw new Error("offline");},disposeTerminal:id=>disposed.push(id)}),
    onActiveSession:id=>active.push(id),
  });
  controller.selectSession("one");
  await controller.sessionAction("one","restore","token");
  assert.deepEqual(active,["one"]);
  assert.deepEqual(disposed,[]);
  controller.dispose();
});


test("an explicit refresh supplies the first fallback read while a healthy stream reconnects", async (t) => {
  const selected = workspace("/workspace");
  const row = session("existing");
  const pending = deferred<SessionInfo[]>();
  const polling = scheduler();
  const socketTiming = scheduler();
  const sockets: WebSocket[] = [];
  let calls = 0, closes = 0, refreshing = false;
  const controller = createWorkspaceSessionController({
    scheduler: polling.scheduler,
    deps: deps({
      listSessions: async () => {
        calls++;
        return refreshing ? pending.promise : [row];
      },
      startUpdates: options => startWorkspaceUpdates({
        ...options,
        scheduler: socketTiming.scheduler,
        createSocket() {
          const socket = { close() { closes++; } } as WebSocket;
          sockets.push(socket);
          return socket;
        },
      }),
    }),
  });
  t.after(() => controller.dispose());

  await controller.adoptRestoredWorkspace(selected);
  controller.setPollingEnabled(true);
  await new Promise(resolve => setImmediate(resolve));
  sockets[0].onmessage?.({
    data: JSON.stringify({
      type: "snapshot", version: 1, workspace: selected.workspaceIdentity,
      instance: "sidecar", generation: 1, sequence: 0, sessions: [row],
    }),
  } as MessageEvent);
  assert.equal(workspaceUpdateSignal(selected.path).healthy, true);
  polling.callbacks.length = 0;

  const before = calls;
  refreshing = true;
  const refresh = controller.refreshSessions();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(closes, 1);
  assert.equal(sockets.length, 2);
  assert.equal(calls - before, 1);
  assert.equal(polling.callbacks.length, 0, "fallback waits for the pending explicit read");

  pending.resolve([row]);
  assert.deepEqual(await refresh, [row]);
  await new Promise(resolve => setImmediate(resolve));
  const nextPoll = polling.callbacks.shift();
  assert.ok(nextPoll, "polling continues if the replacement stream is still unavailable");
  nextPoll();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls - before, 2);
});

test("healthy update stream fences an older REST response and disconnect restores polling", async () => {
  const stale = deferred<SessionInfo[]>();
  let streamOptions: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0] | undefined;
  let calls = 0;
  const lists: string[][] = [];
  const timing = scheduler();
  const controller = createWorkspaceSessionController({
    scheduler: timing.scheduler,
    deps: deps({
      listSessions: async () => { calls++; return calls === 2 ? stale.promise : [session("current")]; },
      startUpdates: options => { streamOptions = options; options.onHealthy(false); return { dispose() {}, resync() {} }; },
    }),
    onSessions: rows => lists.push(rows.map(row => row.id)),
  });
  await controller.adoptRestoredWorkspace(workspace("/workspace"));
  controller.setPollingEnabled(true);
  await Promise.resolve(); await Promise.resolve();
  assert.ok(streamOptions);
  streamOptions.onHealthy(true); streamOptions.onSessions([session("new")]);
  stale.resolve([session("stale")]); await Promise.resolve(); await Promise.resolve();
  assert.deepEqual(lists.at(-1), ["new"]);
  const before = calls;
  streamOptions.onHealthy(false);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls, before, "a populated list gives the replacement stream time to recover");
  const reconnectGrace = timing.callbacks.at(-1);
  assert.ok(reconnectGrace);
  reconnectGrace();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls, before + 1, "a slow reconnect starts one fallback read");
  controller.dispose();
});

test("recovery, workspace replacement and an explicit refresh cancel the deferred fallback read", async t => {
  for (const next of ["recovery", "workspace replacement", "explicit refresh"] as const) {
    await t.test(next, async t => {
      let stream!: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0];
      const timers = new Set<() => void>();
      const pending = deferred<SessionInfo[]>();
      let reads = 0;
      const controller = createWorkspaceSessionController({
        scheduler: {
          set(callback) { timers.add(callback); return callback; },
          clear(handle) { timers.delete(handle as () => void); },
        },
        deps: deps({
          listSessions: async () => ++reads === 3 ? pending.promise : [session("current")],
          startUpdates: options => {
            stream = options;
            return { dispose() {}, resync() { options.onHealthy(false); } };
          },
        }),
      });
      t.after(() => controller.dispose());
      await controller.adoptRestoredWorkspace(workspace("/workspace"));
      controller.setPollingEnabled(true);
      await new Promise(resolve => setImmediate(resolve));
      stream.onHealthy(true);
      stream.onSessions([session("current")]);
      const before = reads;

      stream.onHealthy(false);
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(reads, before);
      assert.equal(timers.size, 1);
      const grace = [...timers][0];

      if (next === "recovery") {
        stream.onHealthy(true);
        stream.onSessions([session("recovered")]);
      } else if (next === "workspace replacement") {
        await controller.adoptRestoredWorkspace(null);
      } else {
        void controller.refreshSessions();
      }
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(timers.size, 0);
      grace(); // Also cover a callback already queued when it was canceled.
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(reads, before + (next === "explicit refresh" ? 1 : 0));
      pending.resolve([session("current")]);
    });
  }
});

for (const opening of ["adopt", "open"] as const) {
  for (const enableInCallback of [true, false]) {
    test(`workspace startup shares the initial list with fallback: ${opening}, synchronous enable=${enableInCallback}`, async t => {
      const response = deferred<SessionInfo[]>();
      const poll = scheduler();
      let reads = 0;
      const controller = createWorkspaceSessionController({
        scheduler: poll.scheduler,
        deps: deps({ listSessions: () => { reads++; return response.promise; } }),
        onWorkspace: info => { if (info && enableInCallback) controller.setPollingEnabled(true); },
      });
      t.after(() => { response.resolve([]); controller.dispose(); });

      const startup = opening === "adopt"
        ? controller.adoptRestoredWorkspace(workspace("/workspace"))
        : controller.openWorkspace("/workspace");
      await new Promise(resolve => setImmediate(resolve));
      if (!enableInCallback) controller.setPollingEnabled(true);
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(reads, 1, "the pending startup read is the first fallback read");
      assert.equal(poll.callbacks.length, 0, "fallback waits for the startup read to settle");

      response.resolve([session("selected")]);
      await startup;
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(poll.callbacks.length, 1);
      poll.callbacks.shift()!();
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(reads, 2, "fallback can read again after its normal delay");
    });
  }
}

test("workspace replacement cancels the previous startup before backend discovery dispatches it", async t => {
  const oldBackend = deferred<string>();
  let urlLookups = 0;
  const reads: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      getBackendUrl: () => ++urlLookups === 1 ? oldBackend.promise : Promise.resolve("http://new"),
      listSessions: async url => { reads.push(url); return []; },
    }),
  });
  t.after(() => { oldBackend.resolve("http://old"); controller.dispose(); });

  const previous = controller.adoptRestoredWorkspace(workspace("/old"));
  await new Promise(resolve => setImmediate(resolve));
  await controller.adoptRestoredWorkspace(workspace("/new"));
  oldBackend.resolve("http://old");
  await previous;
  assert.deepEqual(reads, ["http://new"]);
});

test("workspace replacement never reuses or publishes the previous startup read", async t => {
  const old = deferred<SessionInfo[]>();
  const current = deferred<SessionInfo[]>();
  let reads = 0;
  const snapshots: string[][] = [];
  const controller = createWorkspaceSessionController({
    scheduler: scheduler().scheduler,
    deps: deps({ listSessions: () => (++reads === 1 ? old : current).promise }),
    onWorkspace: info => { if (info) controller.setPollingEnabled(true); },
    onSessions: rows => snapshots.push(rows.map(row => row.id)),
  });
  t.after(() => { old.resolve([]); current.resolve([]); controller.dispose(); });

  const previous = controller.adoptRestoredWorkspace(workspace("/old"));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(reads, 1);
  const replacement = controller.adoptRestoredWorkspace(workspace("/new"));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(reads, 2);

  old.resolve([session("stale")]);
  await previous;
  assert.deepEqual(snapshots.at(-1), []);
  current.resolve([session("current")]);
  await replacement;
  assert.deepEqual(snapshots.at(-1), ["current"]);
});

for (const opening of ["adopt", "open"] as const) {
  for (const userNavigates of [false, true]) {
    test(`${opening}: stream winning initial REST restores the remembered session; navigation=${userNavigates}`, async () => {
      const delayed = deferred<SessionInfo[]>();
      const started = deferred<Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0]>();
      const active: Array<string | null> = [];
      let controller!: ReturnType<typeof createWorkspaceSessionController>;
      controller = createWorkspaceSessionController({
        scheduler: scheduler().scheduler,
        deps: deps({
          setWorkspace: async () => workspace("/workspace", "remembered"),
          listSessions: () => delayed.promise,
          startUpdates: options => { started.resolve(options); options.onHealthy(false); return { dispose() {}, resync() {} }; },
        }),
        onWorkspace: value => { if (value) controller.setPollingEnabled(true); },
        onActiveSession: id => active.push(id),
      });
      const openingPromise = opening === "adopt"
        ? controller.adoptRestoredWorkspace(workspace("/workspace", "remembered"))
        : controller.openWorkspace("/workspace");
      const stream = await started.promise;
      if (userNavigates) controller.selectSession("other");
      stream.onHealthy(true); stream.onSessions([session("remembered"), session("other")]);
      assert.equal(active.at(-1), userNavigates ? "other" : "remembered");
      delayed.resolve([]); await openingPromise;
      assert.equal(active.at(-1), userNavigates ? "other" : "remembered");
      controller.dispose();
    });
  }
}

for (const opening of ["adopt", "open"] as const) {
  test(`${opening}: REST restoration publishes the matching list before its active session`, async () => {
    let published: readonly SessionInfo[] = [];
    const active: Array<string|null> = [];
    const controller = createWorkspaceSessionController({
      deps: deps({ setWorkspace: async () => workspace("/workspace", "remembered"), listSessions: async () => [session("remembered")] }),
      onSessions: rows => { published = rows; },
      onActiveSession: id => { if (id) assert.ok(published.some(row => row.id === id), "restore must never publish an active ID before its list"); active.push(id); },
    });
    if (opening === "adopt") await controller.adoptRestoredWorkspace(workspace("/workspace", "remembered"));
    else await controller.openWorkspace("/workspace");
    assert.equal(active.at(-1), "remembered");
    controller.dispose();
  });
}

for (const action of ["restore", "delete"] as const) {
  for (const fails of [false,true]) {
    if (action === "delete" && !fails) continue;
    for (const changesSelection of [false,true]) {
      test(`${action} error=${fails}: accepted stream reconciles removed target before stale REST; navigation=${changesSelection}`, async () => {
        const oldList = deferred<SessionInfo[]>();
        const request = deferred<void>();
        let streamOptions!: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0];
        const active: Array<string|null> = [], disposed: string[] = [];
        let delayLists = false;
        const controller = createWorkspaceSessionController({
          scheduler: scheduler().scheduler,
          deps: deps({
            listSessions: async () => delayLists ? oldList.promise : [session("target"), session("other")],
            sessionAction: async () => { await request.promise; if (fails) throw new Error("Action partially failed"); },
            disposeTerminal: id => disposed.push(id),
            startUpdates: options => {
              streamOptions = options; options.onHealthy(false);
              return { dispose() {}, resync() { options.onHealthy(false); } };
            },
          }),
          onActiveSession: id => active.push(id),
        });
        await controller.adoptRestoredWorkspace(workspace("/workspace"));
        controller.setPollingEnabled(true); await Promise.resolve(); await Promise.resolve();
        streamOptions.onHealthy(true); streamOptions.onSessions([session("target"), session("other")]);
        controller.selectSession("target");
        delayLists = true;
        const operation = controller.sessionAction("target", action, "token").catch(error => error);
        request.resolve();
        await new Promise(resolve => setImmediate(resolve));
        if (changesSelection) controller.selectSession("other");
        streamOptions.onHealthy(true); streamOptions.onSessions([session("other")]);
        assert.deepEqual(disposed,["target"], "accepted authority must reconcile even while REST is pending");
        assert.equal(active.at(-1), changesSelection ? "other" : null);
        oldList.resolve([session("target"), session("other")]); await operation;
        assert.deepEqual(disposed,["target"]); assert.equal(active.at(-1), changesSelection ? "other" : null);
        controller.dispose();
      });
    }
  }
}

for (const changesSelection of [false,true]) {
  test(`pre-mutation fallback cannot consume post-action stream reconciliation; navigation=${changesSelection}`, async () => {
    const earlier = deferred<SessionInfo[]>(), actionList = deferred<SessionInfo[]>(), request = deferred<void>();
    const timing = scheduler();
    let phase = "initial", resyncs = 0;
    let stream!: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0];
    const active: Array<string|null> = [], disposed: string[] = [];
    const controller = createWorkspaceSessionController({
      scheduler: timing.scheduler,
      deps: deps({
        listSessions: async () => phase === "during" ? earlier.promise : phase === "after" ? actionList.promise : [session("target"),session("other")],
        sessionAction: () => request.promise,
        disposeTerminal: id => disposed.push(id),
        startUpdates: options => { stream = options; options.onHealthy(false); return { dispose() {}, resync() { resyncs++; options.onHealthy(false); } }; },
      }),
      onActiveSession: id => active.push(id),
    });
    await controller.adoptRestoredWorkspace(workspace("/workspace"));
    controller.setPollingEnabled(true); await new Promise(resolve=>setImmediate(resolve));
    controller.selectSession("target");
    const operation = controller.sessionAction("target","restore","token");
    phase = "during";
    assert.ok(timing.callbacks.length); timing.callbacks.at(-1)!();
    await new Promise(resolve=>setImmediate(resolve));
    phase = "after"; request.resolve(); await new Promise(resolve=>setImmediate(resolve));
    earlier.resolve([session("target"),session("other")]); await new Promise(resolve=>setImmediate(resolve));
    if (changesSelection) controller.selectSession("other");
    stream.onHealthy(true); stream.onSessions([session("other")]);
    assert.deepEqual(disposed,["target"]);
    assert.equal(active.at(-1),changesSelection ? "other" : null);
    assert.ok(resyncs > 0,"post-action refresh must fence an initial socket query that is still connecting");
    actionList.resolve([session("target"),session("other")]); await operation;
    assert.deepEqual(disposed,["target"]); controller.dispose();
  });
}


for (const replacement of ["admission", "foreground", "workspace", "source", "disposal"] as const) {
  for (const outcome of ["success", "failure"] as const) {
    test(`replaced ${replacement} identity ignores an old refresh ${outcome}`, async () => {
      const old = deferred<SessionInfo[]>();
      const snapshots: string[][] = [];
      const statuses: string[] = [];
      let calls = 0;
      const controller = createWorkspaceSessionController({
        deps: deps({ listSessions: async () => ++calls === 1 ? old.promise : [session("current")] }),
        onSessions: rows => snapshots.push(rows.map(row => row.id)),
        onSessionSourceStatus: status => statuses.push(status),
      });
      const pending = controller.refreshSessions();
      await new Promise(resolve => setImmediate(resolve));
      if (replacement === "admission") {
        controller.setAdmissionEnabled(false);
        controller.setAdmissionEnabled(true);
      } else if (replacement === "foreground") await controller.createSession({});
      else if (replacement === "workspace") await controller.adoptRestoredWorkspace(workspace("/new"));
      else if (replacement === "source") controller.setPollingEnabled(false);
      else controller.dispose();
      if (replacement !== "disposal") await controller.refreshSessions();
      const currentSnapshots = snapshots.slice();
      const currentStatuses = statuses.slice();
      if (outcome === "success") old.resolve([session("obsolete")]);
      else old.reject(new Error("obsolete failure"));
      assert.equal(await pending, null);
      assert.deepEqual(snapshots, currentSnapshots);
      assert.deepEqual(statuses, currentStatuses);
      controller.dispose();
    });
  }
}

for (const entry of ["restore", "open"] as const) {
  test("workspace stream uses the Windows canonical identity after " + entry, async (t) => {
    const path = "C:\\Users\\test\\project";
    const workspaceIdentity = "\\\\?\\" + path;
    const info = { ...workspace(path), workspaceIdentity };
    let socketUrl: string | undefined;
    const socket = { close() {} } as WebSocket;
    const polling = scheduler().scheduler;
    const snapshots: string[][] = [];
    const controller = createWorkspaceSessionController({
      scheduler: polling,
      deps: deps({
        setWorkspace: async () => info,
        startUpdates: options => startWorkspaceUpdates({
          ...options,
          scheduler: polling,
          createSocket: url => { socketUrl = url; return socket; },
        }),
      }),
      onSessions: rows => snapshots.push(rows.map(row => row.id)),
    });
    t.after(() => controller.dispose());

    if (entry === "restore") await controller.adoptRestoredWorkspace(info);
    else await controller.openWorkspace(path);
    controller.setPollingEnabled(true);
    await new Promise(resolve => setImmediate(resolve));

    assert.ok(socketUrl);
    assert.equal(new URL(socketUrl).searchParams.get("workspace"), workspaceIdentity);
    assert.ok(socket.onmessage);
    socket.onmessage({
      data: JSON.stringify({
        type: "snapshot", version: 1, workspace: workspaceIdentity,
        instance: "sidecar", generation: 1, sequence: 0, sessions: [session("pushed")],
      }),
    } as MessageEvent);
    assert.deepEqual(snapshots.at(-1), ["pushed"]);
    assert.equal(workspaceUpdateSignal(workspaceIdentity).healthy, true);
  });
}

test("an old REST failure cannot mark a healthy stream snapshot unavailable", async () => {
  const old = deferred<SessionInfo[]>();
  let stream: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0] | undefined;
  let calls = 0;
  const statuses: string[] = [];
  const snapshots: string[][] = [];
  const controller = createWorkspaceSessionController({
    scheduler: scheduler().scheduler,
    deps: deps({
      listSessions: async () => ++calls === 2 ? old.promise : [],
      startUpdates: options => { stream = options; return { dispose() {}, resync() {} }; },
    }),
    onSessions: rows => snapshots.push(rows.map(row => row.id)),
    onSessionSourceStatus: status => statuses.push(status),
  });
  await controller.adoptRestoredWorkspace(workspace("/workspace"));
  controller.setPollingEnabled(true);
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(stream);
  stream.onHealthy(true);
  stream.onSessions([session("stream-current")]);
  statuses.length = 0;
  old.reject(new Error("obsolete REST failure"));
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(statuses, []);
  assert.deepEqual(snapshots.at(-1), ["stream-current"]);
  controller.dispose();
});


for (const outcome of ["success", "failure"] as const) {
  test(`an older overlapping REST ${outcome} cannot replace a newer refresh`, async () => {
    const first = deferred<SessionInfo[]>(), second = deferred<SessionInfo[]>();
    const snapshots: string[][] = [], statuses: string[] = [];
    let calls = 0;
    const controller = createWorkspaceSessionController({
      deps: deps({ listSessions: () => ++calls === 1 ? first.promise : second.promise }),
      onSessions: rows => snapshots.push(rows.map(row => row.id)),
      onSessionSourceStatus: status => statuses.push(status),
    });
    const old = controller.refreshSessions();
    const current = controller.refreshSessions();
    second.resolve([session("newer")]);
    await current;
    if (outcome === "success") first.resolve([session("older")]);
    else first.reject(new Error("old failure"));
    assert.equal(await old, null);
    assert.deepEqual(snapshots, [["newer"]]);
    assert.deepEqual(statuses, ["ready"]);
    controller.dispose();
  });
}

test("a new stream snapshot fences an explicit REST refresh started while the stream was already healthy", async () => {
  const pending = deferred<SessionInfo[]>();
  let stream: Parameters<NonNullable<WorkspaceSessionControllerDeps["startUpdates"]>>[0] | undefined;
  let defer = false;
  const snapshots: string[][] = [];
  const controller = createWorkspaceSessionController({
    scheduler: scheduler().scheduler,
    deps: deps({
      listSessions: async () => defer ? pending.promise : [],
      startUpdates: options => { stream = options; return { dispose() {}, resync() {} }; },
    }),
    onSessions: rows => snapshots.push(rows.map(row => row.id)),
  });
  await controller.adoptRestoredWorkspace(workspace("/workspace"));
  controller.setPollingEnabled(true);
  assert.ok(stream);
  stream.onHealthy(true);
  await new Promise(resolve => setImmediate(resolve));
  defer = true;
  const refresh = controller.refreshSessions();
  await new Promise(resolve => setImmediate(resolve));
  stream.onSessions([session("stream-newer")]);
  pending.resolve([session("REST-older")]);
  assert.equal(await refresh, null);
  assert.deepEqual(snapshots.at(-1), ["stream-newer"]);
  controller.dispose();
});

for (const outcome of ["success", "failure"] as const) {
  test(`resume publishes immediate progress, suppresses duplicates and clears after ${outcome}`, async () => {
    const response = deferred<SessionInfo>();
    const progress: string[][] = [];
    const errors: string[] = [];
    let requests = 0;
    const controller = createWorkspaceSessionController({
      deps: deps({ resumeSession: async () => { requests++; return response.promise; } }),
      onResumingSessions: ids => progress.push([...ids]),
      onError: error => errors.push(error.message),
    });
    const operation = controller.resumeSession("one");
    assert.deepEqual(progress, [["one"]], "progress precedes backend readiness");
    const duplicate = controller.resumeSession("one");
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(requests, 1);
    if (outcome === "success") response.resolve(session("one"));
    else response.reject(new Error("startup failed"));
    await Promise.all([operation, duplicate]);
    assert.deepEqual(progress, [["one"], []]);
    assert.equal(errors.length, outcome === "failure" ? 1 : 0);
    controller.dispose();
  });
}

for (const invalidation of ["admission", "workspace", "disposal"] as const) {
  test(`resume does not dispatch after ${invalidation} invalidates a pending backend lookup`, async () => {
    const backend = deferred<string>();
    const requests: Array<[string, string]> = [];
    const errors: string[] = [];
    let delayLookup = true;
    const controller = createWorkspaceSessionController({
      deps: deps({
        getBackendUrl: () => delayLookup ? backend.promise : Promise.resolve("http://replacement"),
        resumeSession: async (url, id) => {
          requests.push([url, id]);
          return session(id);
        },
      }),
      onError: error => errors.push(error.key),
    });

    const pending = controller.resumeSession("remembered", "exact");
    delayLookup = false;
    if (invalidation === "admission") {
      controller.setAdmissionEnabled(false);
      controller.setAdmissionEnabled(true);
    } else if (invalidation === "workspace") {
      await controller.adoptRestoredWorkspace(workspace("/replacement"));
    } else {
      controller.dispose();
    }
    backend.resolve("http://original");
    await pending;

    assert.deepEqual(requests, []);
    assert.deepEqual(errors, []);
    controller.dispose();
  });
}

test("resumes for separate sessions can both dispatch after a shared backend lookup", async () => {
  const backend = deferred<string>();
  const requests: string[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      getBackendUrl: () => backend.promise,
      resumeSession: async (_url, id) => {
        requests.push(id);
        return session(id);
      },
    }),
  });

  const one = controller.resumeSession("one");
  const two = controller.resumeSession("two");
  backend.resolve("http://backend");
  await Promise.all([one, two]);

  assert.deepEqual(requests, ["one", "two"]);
  controller.dispose();
});

for (const firstReply of ["one", "two"] as const) {
  test(`concurrent resumes both publish their rows when ${firstReply} settles first`, async () => {
    const rows = [session("one", "dead", "ended"), session("two", "dead", "ended")];
    const replies = { one: deferred<SessionInfo>(), two: deferred<SessionInfo>() };
    const dispatched: string[] = [];
    const selections: Array<string | null> = [];
    let latest: readonly SessionInfo[] = [];
    const controller = createWorkspaceSessionController({
      deps: deps({
        listSessions: async () => rows,
        resumeSession: (_url, id) => {
          dispatched.push(id);
          return id === "one" ? replies.one.promise : replies.two.promise;
        },
      }),
      onSessions: rows => { latest = rows; },
      onActiveSession: id => selections.push(id),
    });

    await controller.refreshSessions();
    const operations = { one: controller.resumeSession("one"), two: controller.resumeSession("two") };
    await Promise.resolve();
    assert.deepEqual(dispatched, ["one", "two"]);
    const secondReply = firstReply === "one" ? "two" : "one";

    replies[firstReply].resolve(session(firstReply));
    await operations[firstReply];
    assert.equal(latest.find(row => row.id === firstReply)?.lifecycle, "alive");
    assert.equal(latest.find(row => row.id === secondReply)?.lifecycle, "dead");
    assert.deepEqual(selections, firstReply === "two" ? ["two"] : []);

    replies[secondReply].resolve(session(secondReply));
    await operations[secondReply];
    assert.deepEqual(latest.map(row => row.lifecycle), ["alive", "alive"]);
    assert.deepEqual(selections, ["two"], "only the latest Resume intent can move focus");
    controller.dispose();
  });
}

test("workspace replacement clears resume progress and an old response cannot clear a new resume", async () => {
  const oldResponse = deferred<SessionInfo>();
  const newResponse = deferred<SessionInfo>();
  const progress: string[][] = [];
  let requests = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({ resumeSession: async () => ++requests === 1 ? oldResponse.promise : newResponse.promise }),
    onResumingSessions: ids => progress.push([...ids]),
  });
  const oldOperation = controller.resumeSession("one");
  await new Promise(resolve => setImmediate(resolve));
  controller.setAdmissionEnabled(false);
  assert.deepEqual(progress.at(-1), []);
  controller.setAdmissionEnabled(true);
  await controller.openWorkspace("/replacement");
  const newOperation = controller.resumeSession("one");
  await new Promise(resolve => setImmediate(resolve));
  oldResponse.resolve(session("one"));
  await oldOperation;
  assert.deepEqual(progress.at(-1), ["one"]);
  newResponse.resolve(session("one"));
  await newOperation;
  assert.deepEqual(progress.at(-1), []);
  controller.dispose();
});

test("a stale startup failure cannot toast or refresh the replacement workspace", async () => {
  const response = deferred<SessionInfo>();
  const errors: string[] = [];
  let lists = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      resumeSession: async () => response.promise,
      listSessions: async () => { lists += 1; return []; },
    }),
    onError: error => errors.push(error.message),
  });
  const operation = controller.resumeSession("old-session");
  await new Promise(resolve => setImmediate(resolve));
  controller.setAdmissionEnabled(false);
  controller.setAdmissionEnabled(true);
  await controller.openWorkspace("/replacement");
  const listCallsBeforeLateFailure = lists;
  response.reject(new ResumeSessionError("Session startup failed. Check sidecar diagnostics before retrying."));
  await operation;
  assert.deepEqual(errors, []);
  assert.equal(lists, listCallsBeforeLateFailure);
  controller.dispose();
});

test("resume forwards the user's chosen strategy", async () => {
  const calls: unknown[] = [];
  const controller = createWorkspaceSessionController({deps: deps({
    resumeSession: async (...args) => { calls.push(args); return session("one", "alive", "running"); },
  })});
  await controller.resumeSession("one", "latest_cwd");
  assert.deepEqual(calls, [["http://backend", "one", "latest_cwd"]]);
  controller.dispose();
});

test("a resume completion updates its row without replacing a newer session selection", async () => {
  const response = deferred<SessionInfo>();
  const started = deferred<void>();
  const selections: Array<string | null> = [];
  let latest: readonly SessionInfo[] = [];
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => [session("one", "dead", "ended"), session("other")],
      resumeSession: () => {
        started.resolve();
        return response.promise;
      },
    }),
    onSessions: rows => { latest = rows; },
    onActiveSession: id => selections.push(id),
  });
  await controller.refreshSessions();
  const resume = controller.resumeSession("one");
  await started.promise;
  controller.selectSession("other");
  response.resolve(session("one"));
  await resume;

  assert.equal(latest.find(row => row.id === "one")?.lifecycle, "alive");
  assert.deepEqual(selections, ["other"]);
  controller.dispose();
});

test("a list read started before resume completes cannot restore the old ended row", async () => {
  const ended = session("one", "dead", "ended");
  const response = deferred<SessionInfo>();
  const listResponse = deferred<SessionInfo[]>();
  const resumeStarted = deferred<void>();
  const listStarted = deferred<void>();
  let latest: readonly SessionInfo[] = [];
  let lists = 0;
  const controller = createWorkspaceSessionController({
    deps: deps({
      listSessions: async () => {
        if (++lists === 1) return [ended];
        listStarted.resolve();
        return listResponse.promise;
      },
      resumeSession: () => {
        resumeStarted.resolve();
        return response.promise;
      },
    }),
    onSessions: rows => { latest = rows; },
  });
  await controller.refreshSessions();
  const resume = controller.resumeSession("one");
  await resumeStarted.promise;
  const refresh = controller.refreshSessions();
  await listStarted.promise;
  response.resolve(session("one"));
  await resume;
  listResponse.resolve([ended]);
  await refresh;

  assert.equal(latest.find(row => row.id === "one")?.lifecycle, "alive");
  controller.dispose();
});

// A workspace that keeps its sessions in SQLite: lists hold running sessions only.
function pagedWorkspace(saved: () => SessionInfo[], overrides: Partial<WorkspaceSessionControllerDeps> = {}) {
  let push!: (rows: SessionInfo[]) => void;
  const asked: Array<string | undefined> = [];
  const state = { sessions: [] as readonly SessionInfo[], active: null as string | null, disposed: [] as string[], isPaged: undefined as boolean | undefined };
  const isRunning = (row: SessionInfo) => row.lifecycle !== "dead";
  const controller = createWorkspaceSessionController({
    scheduler: scheduler().scheduler,
    onSessions: rows => { state.sessions = rows; },
    onActiveSession: id => { state.active = id; },
    deps: deps({
      setWorkspace: async (_url, path) => ({ ...workspace(path), sessionReadProtocol: 2 }),
      listSessions: async (_url, selected) => {
        asked.push(selected);
        return saved().filter(row => isRunning(row) || row.id === selected);
      },
      disposeTerminal: id => { state.disposed.push(id); },
      startUpdates: options => {
        state.isPaged = options.isPaged;
        push = rows => { options.onHealthy(true); options.onSessions(rows); };
        return { dispose() {}, resync() { options.onHealthy(false); } };
      },
      ...overrides,
    }),
  });
  return {
    controller, state, asked,
    async open() { await controller.openWorkspace("/repo"); controller.setPollingEnabled(true); },
    push: (rows: SessionInfo[]) => push(rows),
    ids: () => state.sessions.map(row => row.id).sort(),
  };
}
const settled = () => new Promise<void>(resolve => setImmediate(resolve));

test("a past session of a SQLite workspace is read before it is shown and stays while live lists change", async () => {
  let saved = [session("live"), session("past", "dead", "ended")];
  const f = pagedWorkspace(() => saved);
  await f.open();
  assert.equal(f.state.isPaged, true);
  assert.deepEqual(f.ids(), ["live"]);
  assert.equal(f.controller.isUnlistedPastSession("past"), true);
  assert.equal(await f.controller.openPastSession("past"), true);
  assert.deepEqual([f.state.active, f.ids()], ["past", ["live", "past"]]);
  const reads = f.asked.length;
  f.push([session("live")]);
  f.push([]);
  await settled();
  assert.deepEqual(f.ids(), ["past"]);
  assert.equal(f.asked.length, reads, "an unchanged past session is not read again");

  saved = [session("live")];
  await assert.rejects(f.controller.openPastSession("gone"), /no longer saved/);
  assert.equal(f.state.active, "past");
  f.controller.dispose();
});

test("browsing past sessions between live updates keeps only the latest history row", async () => {
  const live = session("live");
  const history = Array.from({ length: 500 }, (_, i) => session(`past-${i}`, "dead", "ended"));
  const f = pagedWorkspace(() => [live, ...history]);
  await f.open();
  for (const row of history) {
    assert.equal(await f.controller.openPastSession(row.id), true);
  }
  assert.equal(f.state.sessions.length, 2);
  assert.deepEqual(f.ids(), ["live", "past-499"]);
  assert.equal(f.state.active, "past-499");
  assert.equal(f.controller.isUnlistedPastSession("past-0"), true, "revisiting needs a fresh read");
  f.controller.dispose();
});

test("a history read keeps newer live rows and replaces the old selection only on success", async () => {
  const slow = deferred<SessionInfo[]>();
  const f = pagedWorkspace(() => [], {
    listSessions: async (_url, selected) => {
      if (selected === "next") return slow.promise;
      return selected ? [session(selected, "dead", "ended")] : [];
    },
  });
  await f.open();
  await f.controller.openPastSession("previous");
  const opening = f.controller.openPastSession("next");
  await settled();
  f.push([session("live")]);
  assert.deepEqual(f.ids(), ["live", "previous"]);
  slow.resolve([session("next", "dead", "ended")]);
  assert.equal(await opening, true);
  assert.deepEqual(f.ids(), ["live", "next"]);
  f.controller.dispose();
});

test("only the last chosen past session is opened", async () => {
  const slow = deferred<SessionInfo[]>();
  const f = pagedWorkspace(() => [], {
    listSessions: async (_url, selected) => selected === "a" ? slow.promise : selected ? [session(selected, "dead")] : [],
  });
  await f.open();
  const first = f.controller.openPastSession("a");
  assert.equal(await f.controller.openPastSession("b"), true);
  slow.resolve([session("a", "dead")]);
  assert.equal(await first, false);
  assert.deepEqual([f.state.active, f.ids()], ["b", ["b"]]);
  f.controller.dispose();
});

test("the selected session is read again when it ends or is changed, and resumes into the live list", async () => {
  let saved = [session("one")];
  const f = pagedWorkspace(() => saved);
  await f.open();
  f.controller.selectSession("one");
  saved = [session("one", "dead", "ended")];
  f.push([]);
  await settled();
  assert.deepEqual(f.state.sessions.map(row => row.lifecycle), ["dead"]);

  saved = [{ ...saved[0], sessionState: "archived", sessionActionToken: "after" }];
  const acting = f.controller.sessionAction("one", "archive", "before");
  // The stream answers first, without the past session.
  await settled();
  f.push([]);
  await acting;
  await settled();
  assert.deepEqual([f.state.active, f.state.sessions[0]?.sessionActionToken], ["one", "after"]);

  await f.controller.resumeSession("one");
  f.push([session("one")]);
  assert.deepEqual(f.state.sessions.map(row => [row.id, row.lifecycle]), [["one", "alive"]]);
  f.controller.dispose();
});

test("an action on a past session that is not open leaves the open one alone", async () => {
  const f = pagedWorkspace(() => [session("live"), session("past", "dead"), session("other", "dead")]);
  await f.open();
  await f.controller.openPastSession("past");
  await f.controller.sessionAction("other", "archive", "token");
  assert.deepEqual([f.state.active, f.state.disposed], ["past", []]);
  await f.controller.sessionAction("past", "delete", "token");
  assert.deepEqual([f.state.active, f.state.disposed, f.ids()], [null, ["past"], ["live"]]);
  f.controller.dispose();
});
