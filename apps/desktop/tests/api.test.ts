import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import type { PeonDiagnostics, SessionInfo, WorkspaceInfo } from "../src/api.ts";
import {
  acceptCleanupRecommendation,
  acceptTaskmasterRecommendation,
  deleteHarness,
  dismissTaskmasterRecommendation,
  duplicateHarness,
  getAdviceRecommendation,
  getAdviceRecommendations,
  sessionAction,
  resumeSession,
  refreshCodingToolUsage,
  getSessionWorkflowObservations,
  listHarnesses,
  negotiateTerminalColorMode,
  removeHarnessProfile,
  saveHarnessConfiguration,
} from "../src/api.ts";

test("coding tool usage refresh uses the sidecar POST and rejects a failed refresh", async (t) => {
  let available = true;
  const codex = { observedAt: "2026-12-14T12:00:00Z", windows: [
    { bucket: "codex", remainingPercent: 75, minutes: 300, resetsAt: 1800000000 },
  ] };
  const antigravity = { observedAt: "2026-12-14T12:00:00Z", windows: [
    { bucket: "Gemini Models", remainingPercent: 99, minutes: 10080, resetsAt: 1800000000 },
  ] };
  const copilot = { observedAt: "2026-12-14T12:00:00Z", windows: [
    { bucket: "Premium interactions", remainingPercent: 39.7, minutes: null, resetsAt: 1800000000 },
    { bucket: "Chat", remainingPercent: 100, minutes: null, resetsAt: null, unlimited: true },
  ] };
  const claudeCode = { observedAt: "2026-12-14T12:00:00Z", windows: [
    { bucket: "claude-code", remainingPercent: 87.5, minutes: 300, resetsAt: 1800000000 },
  ] };
  t.mock.method(globalThis, "fetch", async (url: string, options?: RequestInit) => {
    assert.equal(url, "http://fixture/harnesses/usage/refresh");
    assert.equal(options?.method, "POST");
    return available ? Response.json({ codex, antigravity, copilot, "claude-code": claudeCode }) : new Response(null, { status: 503 });
  });
  assert.deepEqual(await refreshCodingToolUsage("http://fixture"), { codex, antigravity, copilot, "claude-code": claudeCode });
  available = false;
  await assert.rejects(refreshCodingToolUsage("http://fixture"));
});

test("terminal color negotiation uses committed mode and keeps legacy resume bodies", async (t) => {
  const globals = globalThis as unknown as { window?: unknown };
  const previousWindow = globals.window;
  globals.window = { orkworks: { getInitialAppearance: () => ({ resolvedTheme: "light" }) } };
  t.after(() => {
    if (previousWindow === undefined) delete globals.window;
    else globals.window = previousWindow;
  });
  const bodies: Array<BodyInit | null | undefined> = [];
  let capabilities: unknown = {};
  t.mock.method(globalThis, "fetch", async (url: string, options?: RequestInit) => {
    if (url.endsWith("/harnesses")) return Response.json(capabilities);
    bodies.push(options?.body);
    return Response.json({ id: "resumed" });
  });

  await resumeSession("http://fixture", "one", undefined, await negotiateTerminalColorMode("http://fixture"));
  capabilities = { terminalColorHintVersion: 3 };
  await resumeSession("http://fixture", "one", "exact", await negotiateTerminalColorMode("http://fixture"));
  capabilities = { terminalColorHintVersion: 1 };
  await resumeSession("http://fixture", "one", undefined, await negotiateTerminalColorMode("http://fixture"));
  capabilities = { terminalColorHintVersion: 1, terminalColorReplyVersion: 1 };
  await resumeSession("http://fixture", "one", undefined, await negotiateTerminalColorMode("http://fixture"));
  capabilities = { terminalColorHintVersion: 1, terminalColorReplyVersion: "1" };
  await resumeSession("http://fixture", "one", undefined, await negotiateTerminalColorMode("http://fixture"));
  assert.deepEqual(bodies, [
    undefined, '{"strategy":"exact"}', '{"terminalColorMode":"light"}',
    '{"terminalColorMode":"light","terminalColorReplyVersion":1}', '{"terminalColorMode":"light"}',
  ]);
});

test("resume uses local startup diagnostics and bounds response reads to 1 KiB", async () => {
  const originalFetch = globalThis.fetch;
  let responseBytesRead = 0;
  globalThis.fetch = async () => {
    const bytes = new TextEncoder().encode(JSON.stringify({
        error: "session_startup_failed",
        message: "ATTACKER CONTROLLED",
        startupFailure: {
          code: "codex_help_timeout",
          operation: "resume",
          occurredAt: "2026-11-07T12:00:00.000Z",
        },
      }) + " ".repeat(2048));
    let offset = 0;
    const response = new Response(new ReadableStream<Uint8Array>({
      pull(controller) {
        const next = bytes.subarray(offset, offset + 256);
        offset += next.byteLength;
        if (next.length) controller.enqueue(next);
        else controller.close();
      },
    }), { status: 500 });
    const body = response.body!;
    Object.defineProperty(response, "body", {
      value: {
        getReader() {
          const reader = body.getReader();
          return {
            async read() {
              const result = await reader.read();
              if (!result.done) responseBytesRead += result.value.byteLength;
              return result;
            },
            cancel: (reason?: unknown) => reader.cancel(reason),
          };
        },
      },
    });
    return response;
  };
  try {
    await assert.rejects(
      resumeSession("http://backend", "s-1"),
      (error: unknown) => {
        assert.match(error instanceof Error ? error.message : "", /Codex session isolation check timed out/);
        assert.doesNotMatch(error instanceof Error ? error.message : "", /ATTACKER CONTROLLED/);
        return true;
      },
    );
    assert.ok(responseBytesRead <= 1024, `read ${responseBytesRead} response bytes`);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("unknown startup codes use a fixed fallback instead of server text", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response(JSON.stringify({
    error: "session_startup_failed",
    message: "secret path /private/tool",
    startupFailure: { code: "future_code", operation: "resume", occurredAt: "2026-11-07T12:00:00.000Z" },
  }), { status: 500 });
  try {
    await assert.rejects(
      resumeSession("http://backend", "s-2"),
      (error: unknown) => {
        assert.equal(error instanceof Error ? error.message : "", "Session startup failed. Check sidecar diagnostics before retrying.");
        assert.equal((error as { startupFailure?: unknown }).startupFailure, undefined);
        return true;
      },
    );
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("an oversized truncated startup body still uses the generic fixed fallback", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response(
    `{"error":"session_startup_failed","message":"${"secret ".repeat(300)}"`,
    { status: 500 },
  );
  try {
    await assert.rejects(
      resumeSession("http://backend", "s-3"),
      (error: unknown) => {
        assert.equal(error instanceof Error ? error.message : "", "Session startup failed. Check sidecar diagnostics before retrying.");
        assert.doesNotMatch(error instanceof Error ? error.message : "", /secret/);
        return true;
      },
    );
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("a truncated object with reordered startup fields cannot expose its message", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response(
    `{"message":"SECRET /private/tool ${"detail ".repeat(200)}","error":"session_startup_failed","startupFailure":{"code":"process_spawn_failed","operation":"resume","occurredAt":"2026-11-07T12:00:00.000Z"}}`,
    { status: 500 },
  );
  try {
    await assert.rejects(
      resumeSession("http://backend", "s-4"),
      (error: unknown) => {
        assert.equal(error instanceof Error ? error.message : "", "Session startup failed. Check sidecar diagnostics before retrying.");
        assert.doesNotMatch(error instanceof Error ? error.message : "", /SECRET|\/private\/tool/);
        return true;
      },
    );
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("SessionInfo type accepts metadata fields", () => {
  const session: SessionInfo = {
    id: "test",
    label: "Test",
    status: "running",
    cwd: "/tmp",
    created_at: "now",
    observedStatus: "waiting_for_input",
    summary: "Needs approval",
    nextAction: "Choose an option",
    needsUserInput: true,
    detectedQuestion: "Proceed?",
    suggestedOptions: ["yes", "no"],
    blockerDescription: "Waiting on user",
    failedCommand: "cargo test",
    failedTest: "integration",
    capacityHints: ["capped"],
    peonLastInference: "2026-06-16T12:00:00Z",
    metadataSource: "process",
    metadataConfidence: 1.0,
    memoryState: "resumable",
    resumeStrategy: "exact",
    resume: {
      state: "available",
      preferredStrategy: "exact",
      harnessSessionId: "sess-123",
      latestFallback: true,
      lastSeenAt: "2026-06-17T12:00:00Z",
    },
    resumedFrom: "older-session",
  };
  assert.equal(session.metadataSource, "process");
  assert.equal(session.metadataConfidence, 1.0);
  assert.equal(session.observedStatus, "waiting_for_input");
  assert.equal(session.needsUserInput, true);
  assert.equal(session.memoryState, "resumable");
  assert.equal(session.resumeStrategy, "exact");
  assert.equal(session.resume?.harnessSessionId, "sess-123");
  assert.equal(session.resumedFrom, "older-session");
});

test("SessionInfo type accepts canonical terminology fields", () => {
  const session: SessionInfo = {
    id: "canonical-test",
    label: "Canonical Test",
    harnessId: "opencode",
    modelProviderId: "openrouter",
    modelId: "deepseek/deepseek-reasoner",
    status: "running",
    cwd: "/tmp/project",
    created_at: "2026-06-25T10:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
  };

  assert.equal(session.harnessId, "opencode");
  assert.equal(session.modelProviderId, "openrouter");
  assert.equal(session.modelId, "deepseek/deepseek-reasoner");
});

test("SessionInfo type accepts connectivity, terminalOutcome, resumeOptions, and activity timestamps", () => {
  const session: SessionInfo = {
    id: "offline-test",
    label: "Offline Test",
    status: "ended",
    connectivity: "offline",
    terminalOutcome: "ended",
    cwd: "/tmp/project",
    created_at: "2026-06-28T09:00:00Z",
    lastActivityAt: "2026-06-28T09:05:00Z",
    lastOutputAt: "2026-06-28T09:06:00Z",
    memoryState: "resumable",
    resumeStrategy: "exact",
    resumeOptions: [
      {
        strategy: "exact",
        label: "Resume exact session",
        available: true,
        preferred: true,
      },
      {
        strategy: "latest_repo",
        label: "Resume latest in repo",
        available: false,
        preferred: false,
        reason: "Harness does not support repo-scoped resume",
      },
    ],
  };

  assert.equal(session.connectivity, "offline");
  assert.equal(session.terminalOutcome, "ended");
  assert.equal(session.lastActivityAt, "2026-06-28T09:05:00Z");
  assert.equal(session.lastOutputAt, "2026-06-28T09:06:00Z");
  assert.equal(session.resumeOptions[1].available, false);
});

test("SessionInfo type accepts capacityCheckPending", () => {
  const session: SessionInfo = {
    id: "pending-test",
    label: "Pending Test",
    status: "running",
    cwd: "/tmp/project",
    created_at: "2026-07-03T09:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
    capacityCheckPending: true,
  };

  assert.equal(session.capacityCheckPending, true);
});

test("SessionInfo type accepts work, lifecycle, and final observed status fields", () => {
  const session: SessionInfo = {
    id: "phase-test",
    label: "Phase Test",
    status: "ended",
    workPhase: "review",
    lifecyclePhase: "ended",
    finalObservedStatus: "blocked",
    cwd: "/tmp/project",
    created_at: "2026-07-04T09:00:00Z",
    memoryState: "remembered",
    resumeStrategy: "none",
  };

  assert.equal(session.workPhase, "review");
  assert.equal(session.lifecyclePhase, "ended");
  assert.equal(session.finalObservedStatus, "blocked");
});

test("api.ts declares canonical terminology aliases on SessionInfo", () => {
  const source = readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");
  assert.match(source, /harnessId\?: string/);
  assert.match(source, /modelProviderId\?: string/);
  assert.match(source, /modelId\?: string/);
});

test("SessionInfo accepts the optional Peon diagnostics contract", () => {
  const diagnostics: PeonDiagnostics = {
    schedulerState: "completed",
    reason: null,
    lastAttemptAt: "2026-08-27T10:00:00Z",
    lastSuccessfulInferenceAt: "2026-08-27T10:00:01Z",
    providerId: "ollama",
    providerModel: "llama3.2",
    attemptCount: 2,
    errorSummary: null,
    observationCount: 3,
  };
  const session: SessionInfo = {
    id: "diagnostics-test",
    label: "Diagnostics Test",
    status: "running",
    cwd: "/tmp/project",
    created_at: "2026-08-27T10:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
    peonDiagnostics: diagnostics,
  };

  assert.equal(session.peonDiagnostics?.schedulerState, "completed");
  assert.equal(session.peonDiagnostics?.observationCount, 3);
});

test("api.ts declares the camelCase Peon diagnostics fields", () => {
  const source = readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");

  assert.match(source, /export interface PeonDiagnostics/);
  assert.match(source, /schedulerState: PeonSchedulerState/);
  assert.match(source, /lastAttemptAt: string \| null/);
  assert.match(source, /lastSuccessfulInferenceAt: string \| null/);
  assert.match(source, /providerId: string \| null/);
  assert.match(source, /providerModel: string \| null/);
  assert.match(source, /attemptCount: number \| null/);
  assert.match(source, /errorSummary: string \| null/);
  assert.match(source, /observationCount: number \| null/);
  assert.match(source, /peonDiagnostics\?: PeonDiagnostics \| null/);
});

test("WorkspaceInfo type has expected shape", () => {
  const ws: WorkspaceInfo = {
    path: "/tmp/project",
    repo_root: "/tmp/project",
    branch: "main",
    dirty: false,
    lastActiveSessionId: "session-1",
    activeHarnessIds: [],
    activeHarnessRevision: 0,
    sessionReadProtocol: 1,
  };
  assert.equal(ws.path, "/tmp/project");
  assert.equal(ws.branch, "main");
  assert.equal(ws.lastActiveSessionId, "session-1");
});

test("the delete action sends the captured token and resolves on 200", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    assert.equal(url, "http://backend/sessions/one/state");
    assert.equal(init?.method, "POST");
    assert.deepEqual(JSON.parse(init?.body as string), { action: "delete", token: "captured-token" });
    return new Response(null, { status: 200 });
  };
  try {
    await assert.doesNotReject(() => sessionAction("http://backend", "one", "delete", "captured-token"));
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("getSessionWorkflowObservations returns the observations array", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = (_url: string | URL | Request, _init?: RequestInit) =>
    Promise.resolve(
      new Response(
        JSON.stringify({
          observations: [
            {
              id: "obs-1",
              sequence: 1,
              observedAt: "2026-09-25T00:00:00Z",
              kind: "obstacle",
              description: "Hit a snag",
              evidence: "concrete evidence",
              reportedImpact: "medium",
              source: "agent",
              confidence: 0.9,
            },
          ],
        }),
        { status: 200 },
      ),
    );
  try {
    const observations = await getSessionWorkflowObservations("http://localhost:0", "test-id");
    assert.equal(observations.length, 1);
    assert.equal(observations[0].description, "Hit a snag");
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("getSessionWorkflowObservations defaults to an empty array when missing", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = (_url: string | URL | Request, _init?: RequestInit) =>
    Promise.resolve(new Response(JSON.stringify({}), { status: 200 }));
  try {
    const observations = await getSessionWorkflowObservations("http://localhost:0", "test-id");
    assert.deepEqual(observations, []);
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("getSessionWorkflowObservations throws on non-ok response", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = (_url: string | URL | Request, _init?: RequestInit) =>
    Promise.resolve(new Response(null, { status: 503 }));
  try {
    await assert.rejects(
      () => getSessionWorkflowObservations("http://localhost:0", "test-id"),
      /get workflow observations failed: 503/,
    );
  } finally {
    globalThis.fetch = origFetch;
  }
});

const V2_HARNESS_FIXTURE = {
  id: "generic-shell",
  name: "Shell",
  launch: { kind: "command-template", command: "sh", args: [] },
  defaultModel: null,
  resume: null,
  models: null,
  peon: null,
  capacity: null,
  sessionSignals: null,
  integration: null,
  voice: null,
};

const HARNESS_ENTRY_FIXTURE = {
  definition: V2_HARNESS_FIXTURE,
  origin: "builtin",
  compatibility: {
    profile: null,
    sessionSignals: null,
    integration: null,
  },
};

test("listHarnesses unwraps effective harness entries and preserves the revision", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = (_url: string | URL | Request, _init?: RequestInit) =>
    Promise.resolve(new Response(JSON.stringify({ documentRevision: "doc-1", harnesses: [HARNESS_ENTRY_FIXTURE] }), { status: 200 }));
  try {
    const result = await listHarnesses("http://localhost:0");
    assert.equal(result.documentRevision, "doc-1");
    assert.equal(result.harnesses[0].id, "generic-shell");
    assert.equal(result.harnesses[0].origin, "builtin");
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("listHarnesses throws on a malformed envelope missing harnesses", async () => {
  const origFetch = globalThis.fetch;
  globalThis.fetch = (_url: string | URL | Request, _init?: RequestInit) =>
    Promise.resolve(new Response(JSON.stringify({ documentRevision: null, notHarnesses: [] }), { status: 200 }));
  try {
    await assert.rejects(() => listHarnesses("http://localhost:0"), /malformed response/);
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("harness mutation wrappers normalize wire entries and preserve the revision contract", async () => {
  const origFetch = globalThis.fetch;
  const requests: Array<{ url: string; init?: RequestInit }> = [];
  globalThis.fetch = (url: string | URL | Request, init?: RequestInit) => {
    requests.push({ url: String(url), init });
    const response = requests.length === 1
      ? { documentRevision: "doc-2", definition: { id: "copilot-local", name: "Copilot Local", launch: { kind: "command-template", command: "copilot-local", args: [], modelPrefix: null } }, proposedId: "copilot-local", proposedName: "Copilot Local" }
      : { documentRevision: "doc-3", harness: { definition: { ...V2_HARNESS_FIXTURE, id: "copilot-local", name: "Copilot Local" }, origin: "custom", compatibility: { profile: "copilot", sessionSignals: { kind: "copilot" }, integration: { kind: "copilot" } } } };
    return Promise.resolve(new Response(JSON.stringify(response), { status: 200 }));
  };
  try {
    const duplicate = await duplicateHarness("http://localhost:0", "copilot");
    assert.equal(duplicate.proposedId, "copilot-local");
    assert.equal(requests[0].init?.method, "POST");
    assert.match(requests[0].url, /\/harnesses\/copilot\/duplicate$/);

    const mutation = await saveHarnessConfiguration("http://localhost:0", {
      mode: "custom",
      harnessId: "copilot-local",
      expectedRevision: "doc-2",
      definition: { id: "copilot-local", name: "Copilot Local", integration: { kind: "copilot" }, launch: { kind: "command-template", command: "copilot-local", args: [], modelPrefix: null } },
    });
    const payload = JSON.parse(String(requests[1].init?.body)) as Record<string, unknown>;
    assert.equal(requests[1].init?.method, "PUT");
    assert.deepEqual(payload, {
      kind: "CustomReplace",
      definition: { id: "copilot-local", name: "Copilot Local", launch: { kind: "command-template", command: "copilot-local", args: [], modelPrefix: null } },
      expectedRevision: "doc-2",
    });
    assert.equal(mutation.documentRevision, "doc-3");
    assert.equal(mutation.harness.id, "copilot-local");
    assert.equal(mutation.harness.profile, "copilot");
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("profile removal and deletion send explicit expected revisions", async () => {
  const origFetch = globalThis.fetch;
  const requests: Array<{ url: string; init?: RequestInit }> = [];
  globalThis.fetch = (url: string | URL | Request, init?: RequestInit) => {
    requests.push({ url: String(url), init });
    const response = requests.length === 1
      ? { documentRevision: "doc-4", harness: HARNESS_ENTRY_FIXTURE }
      : { documentRevision: "doc-5" };
    return Promise.resolve(new Response(JSON.stringify(response), { status: 200 }));
  };
  try {
    await removeHarnessProfile("http://localhost:0", "copilot-local", "doc-3");
    await deleteHarness("http://localhost:0", "copilot-local", "doc-4");
    assert.equal(requests[0].init?.method, "POST");
    assert.equal(requests[0].init?.body, JSON.stringify({ expectedRevision: "doc-3" }));
    assert.equal(requests[1].init?.method, "DELETE");
    assert.equal(requests[1].init?.body, JSON.stringify({ expectedRevision: "doc-4" }));
  } finally {
    globalThis.fetch = origFetch;
  }
});

test("harness contracts keep the renderer, preload, and Electron-main boundaries explicit", () => {
  const rendererApi = readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");
  const mainContract = readFileSync(new URL("../electron/activeHarnessIntegration.ts", import.meta.url), "utf8");
  const preload = readFileSync(new URL("../electron/preload.ts", import.meta.url), "utf8");

  assert.match(rendererApi, /mapHarnessEntry/);
  assert.match(rendererApi, /stripDerivedHarnessFields/);
  assert.match(mainContract, /export interface ElectronHarnessConfig/);
  assert.match(mainContract, /origin: HarnessOrigin/);
  assert.match(mainContract, /documentRevision: string \| null/);
  assert.match(preload, /saveActiveHarnessesWithIntegrations/);
  assert.doesNotMatch(rendererApi, /from ["']\.\.\/electron\//);
});

test("Taskmaster API routes recommendation reads and mutations through the advice bridge", async () => {
  let listed: unknown[] | undefined;
  let dismissed: unknown[] | undefined;
  const origWindow = (globalThis as unknown as { window?: unknown }).window;
  (globalThis as unknown as { window: unknown }).window = {
    orkworks: {
      getAdviceRecommendations: (...args: unknown[]) => {
        listed = args;
        return Promise.resolve({ protocolVersion: 3, recommendations: [], diagnostics: [] });
      },
      dismissAdviceRecommendation: (...args: unknown[]) => {
        dismissed = args;
        return Promise.resolve({ protocolVersion: 3 });
      },
    },
  };
  try {
    const response = await getAdviceRecommendations("http://localhost:0", "/repo");
    assert.deepEqual(response, { protocolVersion: 3, recommendations: [], diagnostics: [] });
    await dismissTaskmasterRecommendation("rec/with spaces", undefined, "/repo");
    assert.deepEqual(dismissed, ["/repo", "rec/with spaces", undefined]);
    assert.deepEqual(listed, ["/repo", "http://localhost:0"]);
  } finally {
    if (origWindow === undefined) delete (globalThis as unknown as { window?: unknown }).window;
    else (globalThis as unknown as { window: unknown }).window = origWindow;
  }
});

test("Taskmaster recommendation types include rollup lifecycle and evidence fields", () => {
  const source = readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");
  assert.match(source, /\| \"dismissed\" \| \"rolled_up\"/);
  assert.match(source, /problemArea\?: string \| null/);
  assert.match(source, /rollupMemberIds: string\[\]/);
  assert.match(source, /rollupMemberDedupeKeys: string\[\]/);
  assert.match(source, /rollupGeneration: number \| null/);
  assert.match(source, /rolledUpBy: string \| null/);
});

test("Taskmaster detail fetch forwards workspace, backend URL, and id through the advice bridge", async () => {
  const origWindow = (globalThis as unknown as { window?: unknown }).window;
  let received: unknown[] | undefined;
  (globalThis as unknown as { window: unknown }).window = {
    orkworks: {
      getAdviceRecommendation: (...args: unknown[]) => {
        received = args;
        return Promise.resolve({ protocolVersion: 3, id: "rollup:member/1", workspaceId: "/repo" });
      },
    },
  };
  try {
    const response = await getAdviceRecommendation("http://localhost:0", "rollup:member/1", "/repo");
    assert.equal(response.id, "rollup:member/1");
    assert.deepEqual(received, ["/repo", "http://localhost:0", "rollup:member/1"]);
  } finally {
    if (origWindow === undefined) delete (globalThis as unknown as { window?: unknown }).window;
    else (globalThis as unknown as { window: unknown }).window = origWindow;
  }
});

test("Taskmaster dismissal sends an optional reason and accepts a successful response", async () => {
  const origWindow = (globalThis as unknown as { window?: unknown }).window;
  let dismissed: unknown[] | undefined;
  (globalThis as unknown as { window: unknown }).window = {
    orkworks: {
      dismissAdviceRecommendation: (...args: unknown[]) => {
        dismissed = args;
        return Promise.resolve({ protocolVersion: 3 });
      },
    },
  };
  try {
    await dismissTaskmasterRecommendation("rec-1", "Not actionable", "/repo");
    assert.deepEqual(dismissed, ["/repo", "rec-1", "Not actionable"]);
  } finally {
    if (origWindow === undefined) delete (globalThis as unknown as { window?: unknown }).window;
    else (globalThis as unknown as { window: unknown }).window = origWindow;
  }
});

test("Taskmaster accept sends the session id and prompt and returns the updated recommendation", async () => {
  const origWindow = (globalThis as unknown as { window?: unknown }).window;
  let accepted: unknown[] | undefined;
  (globalThis as unknown as { window: unknown }).window = {
    orkworks: {
      acceptAdviceRecommendation: (...args: unknown[]) => {
        accepted = args;
        return Promise.resolve({ protocolVersion: 3, id: "rec-1", status: "accepted", targetSessionId: "session-active" });
      },
    },
  };
  try {
    const result = await acceptTaskmasterRecommendation("rec/with spaces", {
      sessionId: "session-active",
      prompt: "Implement the fix",
    }, "/repo");
    assert.deepEqual(accepted, [
      "/repo",
      "rec/with spaces",
      { sessionId: "session-active", prompt: "Implement the fix" },
    ]);
    assert.equal((result as { targetSessionId: string }).targetSessionId, "session-active");
  } finally {
    if (origWindow === undefined) delete (globalThis as unknown as { window?: unknown }).window;
    else (globalThis as unknown as { window: unknown }).window = origWindow;
  }
});

test("Cleanup accept posts through the same bridge without a session id", async () => {
  const origWindow = (globalThis as unknown as { window?: unknown }).window;
  let accepted: unknown[] | undefined;
  (globalThis as unknown as { window: unknown }).window = {
    orkworks: {
      acceptAdviceRecommendation: (...args: unknown[]) => {
        accepted = args;
        return Promise.resolve({
          protocolVersion: 3,
          recommendation: { id: "cleanup-card", status: "completed" },
          skipped: [],
        });
      },
    },
  };
  try {
    const result = await acceptCleanupRecommendation("cleanup-card", "/repo");
    assert.deepEqual(accepted, ["/repo", "cleanup-card", {}]);
    assert.deepEqual(result, {
      protocolVersion: 3,
      recommendation: { id: "cleanup-card", status: "completed" },
      skipped: [],
    });
  } finally {
    if (origWindow === undefined) delete (globalThis as unknown as { window?: unknown }).window;
    else (globalThis as unknown as { window: unknown }).window = origWindow;
  }
});

test("renderer API does not expose the unauthenticated recommendation completion endpoint", () => {
  const source = readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");
  assert.doesNotMatch(source, /completeTaskmasterRecommendation/);
});

test("App routes active harness saves through the combined preload operation", () => {
  const source = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");

  assert.match(source, /window\.orkworks\.saveActiveHarnessesWithIntegrations\(ids\)/);
});

test("App only updates active harness ids after persisted active-harness saves", () => {
  const source = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");

  assert.match(
    source,
    /if \(result\.activeHarnesses\.outcome === "persisted"\)\s*\{\s*setActiveHarnessIds\(ids\);/s,
  );
});

test("App routes a scoped active-harness save through the single-row immediate-enable preload operation", () => {
  const source = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");

  assert.match(
    source,
    /const result = scope\s*\n\s*\? await window\.orkworks\.enableHarnessIntegrationImmediate\(ids, scope\.adapterId, scope\.targetId\)\s*\n\s*: await window\.orkworks\.saveActiveHarnessesWithIntegrations\(ids\);/,
  );
});


test("delete distinguishes incomplete cleanup from an unknown outcome without suggesting a retry", async () => {
  const original = globalThis.fetch;
  const incomplete = "The session record was removed, but cleanup is incomplete. Review remaining local data before restoring any backup.";
  const uncertain = "Session deletion could not be confirmed. Check the session and remaining local data before taking further action.";
  try {
    for (const [response, expected] of [
      [new Response(incomplete, { status: 500 }), incomplete],
      [new Response(null, { status: 500 }), uncertain],
      [new Response(null, { status: 404 }), uncertain],
      [new Response("Close is still finishing", { status: 409 }), "Close is still finishing"],
      [null, uncertain],
    ] as const) {
      let calls = 0;
      globalThis.fetch = async () => {
        calls++;
        if (!response) throw new TypeError("lost connection");
        return response;
      };
      await assert.rejects(sessionAction("http://backend", "one", "delete", "token"),
        error => error instanceof Error && error.message === expected);
      assert.equal(calls, 1);
    }
  } finally { globalThis.fetch = original; }
});

test("session actions send captured intent and token and retain conflict diagnostics", async () => {
  const original = globalThis.fetch;
  try {
    globalThis.fetch = async (url, init) => {
      assert.equal(url, "http://backend/sessions/one/state");
      assert.equal(init?.method, "POST");
      assert.deepEqual(JSON.parse(init?.body as string), { action: "archive", token: "captured-token" });
      return new Response(JSON.stringify({ error: "Session changed; refresh and try again" }), { status: 409 });
    };
    await assert.rejects(sessionAction("http://backend", "one", "archive", "captured-token"), /Session changed; refresh and try again/);
  } finally { globalThis.fetch = original; }
});


test("session actions preserve the sidecar's plain-text close and stale-token errors", async () => {
  const original = globalThis.fetch;
  try {
    for (const message of ["Close is still finishing; refresh and try again", "Session changed; refresh and try again"]) {
      globalThis.fetch = async () => new Response(message, { status: 409 });
      await assert.rejects(sessionAction("http://backend", "one", "archive", "old-token"), error => error instanceof Error && error.message === message);
    }
  } finally { globalThis.fetch = original; }
});

test("resume sends the selected strategy and surfaces an unavailable-option reason", async () => {
  const previous = globalThis.fetch;
  const requests: unknown[] = [];
  globalThis.fetch = async (_url, init) => { requests.push(init?.body ? JSON.parse(String(init.body)) : null); return new Response("Selected resume option is no longer available. Refresh and choose again.", {status: 409}); };
  try {
    await assert.rejects(resumeSession("http://backend", "one", "latest_cwd"), /Selected resume option is no longer available/);
    assert.deepEqual(requests, [{strategy: "latest_cwd"}]);
  } finally { globalThis.fetch = previous; }
});
