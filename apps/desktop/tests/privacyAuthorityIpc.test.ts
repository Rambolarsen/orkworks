import test from "node:test";
import assert from "node:assert/strict";
import { installPrivacyAuthorityIpc, revokePeonBeforePreferenceChange } from "../electron/privacyAuthority.ts";

const revision = Array.from({length: 16}, (_, i) => i === 6 ? 64 : i === 8 ? 128 : i);
const stored = { dispatchIntegration: "active", state: "stored", revision: null, locallyDenied: false, grants: [] };
const mutated = {...stored, revision};
function fixture(response: unknown = undefined, changeAt?: "queue" | "fetch", assertPeonSettingsRestored = () => {}) {
  let peonRestore: Promise<void> | undefined;
  const handlers = new Map<string, (event: unknown, ...args: unknown[]) => Promise<unknown>>();
  const calls: { url: string; init?: RequestInit }[] = [];
  const dispatchOrder: string[] = [];
  const abort = new AbortController();
  let current = true;
  let queued = 0;
  installPrivacyAuthorityIpc({
    handle: (name, handler) => handlers.set(name, handler),
    assertPeonSettingsRestored,
    pendingPeonRestore: () => peonRestore,
    duringPeonAuthorityChange: async operation => { dispatchOrder.push("invalidate capture"); return operation(); },
    withReady: async (operation) => operation({ port: 1234, token: "synthetic-desktop-token", signal: abort.signal, assertCurrent: () => { if (!current) throw Error("Sidecar changed"); } }),
    enqueueSettingsWrite: async (operation) => { queued++; if (changeAt === "queue") current = false; return operation(); },
    fetcher: async (url, init) => { dispatchOrder.push("request"); calls.push({url,init}); if (changeAt === "fetch") current = false; return response instanceof Response ? response : new Response(JSON.stringify(response === undefined ? (init?.method === "POST" ? mutated : stored) : response)); },
  });
  return { handlers, calls, dispatchOrder, abort,
    restoring: (pending: Promise<void>) => { peonRestore = pending; },
    stale: () => { current = false; }, queued: () => queued,
    invoke: async (name: string, ...args: unknown[]) => handlers.get(name)!(undefined, ...args) };
}

test("stored authority uses fixed desktop-private transport and only bounded removal actions", async () => {
  const f = fixture();
  assert.deepEqual(await f.invoke("get-privacy-authority"), stored);
  assert.equal(f.calls[0].url, "http://127.0.0.1:1234/settings/privacy/authority");
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-open-plan-token"), "synthetic-desktop-token");
  assert.equal(f.calls[0].init?.method, "GET");
  assert.equal(f.calls[0].init?.redirect, "error");
  assert.equal(f.calls[0].init?.cache, "no-store");
  assert.deepEqual(await f.invoke("mutate-privacy-authority", { action: "revokeAll", expectedRevision: null }), mutated);
  assert.equal(f.queued(), 1);
  assert.deepEqual(JSON.parse(f.calls[1].init?.body as string), { action: "revokeAll", expectedRevision: null });
  for (const raw of [{ action: "approve" }, { action: "revokePeon", expectedRevision: null }, { action: "revokeAll" }, { action: "revokeAll", expectedRevision: null, url: "https://other.invalid" }]) {
    await assert.rejects(f.invoke("mutate-privacy-authority", raw), /Invalid privacy authority request/);
  }
  assert.equal(f.calls.length, 2);
  f.stale();
  await assert.rejects(f.invoke("get-privacy-authority"), /Sidecar changed/);
  assert.equal(f.calls.length, 2);
});

test("authority never forwards unrecognized response data or a failed response as success", async () => {
  const unrelated = fixture({ ...stored, rawFile: "synthetic-private-content" });
  assert.deepEqual(await unrelated.invoke("get-privacy-authority"), stored);
  await assert.rejects(fixture({ ...stored, revision: [1] }).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  await assert.rejects(fixture(new Response("synthetic-failure", {status: 409})).invoke("get-privacy-authority"), /409/);
  await assert.rejects(fixture(new Response("x".repeat(2 * 1024 * 1024 + 1))).invoke("get-privacy-authority"), /too large/);
});

const pendingId = "c73c6d32-88fa-42cc-8f02-11b0cf80acba";
const recoveryToken = Array.from({length: 32}, (_, i) => i);

test("all exact removal and recovery actions are preserved, but malformed revisions never dispatch", async () => {
  const f = fixture();
  const actions = [
    { action: "revokeGrant", expectedRevision: revision, grantRevision: revision },
    { action: "recoverPending", pendingId },
    { action: "recoverCorrupt", recoveryToken },
  ];
  for (const action of actions) {
    await f.invoke("mutate-privacy-authority", action);
    assert.deepEqual(JSON.parse(f.calls.at(-1)!.init?.body as string), action);
  }
  const sparse = [...revision]; delete sparse[0];
  for (const request of [
    {action: "revokeGrant", expectedRevision: sparse, grantRevision: revision},
    {action: "revokeAll", expectedRevision: [1]},
    {action: "recoverPending", pendingId: "not-an-id"},
    {action: "recoverCorrupt", recoveryToken: Array(32).fill(256)},
    {action: "recoverCorrupt", recoveryToken, rawFile: "private"},
  ]) await assert.rejects(f.invoke("mutate-privacy-authority", request), /Invalid privacy authority request/);
  assert.equal(f.calls.length, 3);
});

test("trusted response projection preserves stored or recovery state without fingerprint or raw content", async () => {
  const grant = { grantRevision: revision, workspace: "/synthetic/workspace", purpose: "peon", provider: "ollama", model: "mock-model", endpoint: "http://127.0.0.1:11434", execution: "unknown", context: "peon_terminal", exclusions: [], disclosureVersion: 1 };
  const view = { ...stored, revision, grants: [grant] };
  assert.deepEqual(await fixture({ ...view, grants: [{...grant, transportFingerprint: "secret", rawContent: "private"}] }).invoke("get-privacy-authority"), view);
  await assert.rejects(fixture({...view, grants: [{...grant, endpoint: "https://user:secret@example.invalid"}]}).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  for (const invalid of [
    {...grant, endpoint: null},
    {...grant, context: "source_code"},
    {...grant, exclusions: ["private.md"]},
  ]) await assert.rejects(fixture({...view, grants: [invalid]}).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  await assert.rejects(fixture({...view, dispatchIntegration: "not-integrated"}).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  await assert.rejects(fixture({...view, grants: [grant, grant]}).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  for (const recovery of [{ dispatchIntegration: "active", state:"recovery-required", pendingId }, {dispatchIntegration:"active",state:"corrupt",recoveryToken }]) {
    assert.deepEqual(await fixture({...recovery,rawFile:"private"}).invoke("get-privacy-authority"), recovery);
  }
});

test("stale queued mutation, stale response and aborted generation do not report success", async () => {
  const queued = fixture(stored, "queue");
  await assert.rejects(queued.invoke("mutate-privacy-authority", {action:"revokeAll",expectedRevision:null}), /Sidecar changed/);
  assert.equal(queued.calls.length, 0);
  const inFlight = fixture(stored, "fetch");
  await assert.rejects(inFlight.invoke("get-privacy-authority"), /Sidecar changed/);
  const aborted = fixture(); aborted.abort.abort();
  await assert.rejects(aborted.invoke("get-privacy-authority"), /Sidecar changed/);
  assert.equal(aborted.calls.length, 0);
});


test("a mutation cannot acknowledge recovery-state output or a stale response body", async () => {
  const action = {action:"revokeAll", expectedRevision:null};
  await assert.rejects(fixture(stored).invoke("mutate-privacy-authority", action), /Invalid privacy authority response/);
  await assert.rejects(fixture({dispatchIntegration:"active",state:"recovery-required",pendingId}).invoke("mutate-privacy-authority", action), /Invalid privacy authority response/);
  let f: ReturnType<typeof fixture>;
  let cancelled = false;
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      f.stale();
      controller.enqueue(new TextEncoder().encode(JSON.stringify(stored)));
    },
    cancel() { cancelled = true; },
  }, {highWaterMark: 0});
  f = fixture(new Response(body));
  await assert.rejects(f.invoke("mutate-privacy-authority", action), /Sidecar changed/);
  assert.equal(cancelled, true);
});

const peonPreview = {
  state: "preview-only",
  dispatchIntegration: "active",
  workspace: "/synthetic/workspace",
  purpose: "peon",
  provider: "ollama",
  model: "mock-model",
  endpoint: "http://127.0.0.1:11434",
  execution: "unknown",
  automatic: true,
  context: "peon_terminal",
  disclosureVersion: 1,
  terminalMayContainPrivateContent: true,
  contextLimits: {
    outputPrefixMaxScalars: 4096,
    titleInstructionPrefixMaxScalars: 4096,
    titleRecentOutputSuffixMaxScalars: 4096,
    derivedPrReferenceMaxCount: 32,
    derivedPrReferenceMaxDigits: 20,
    derivedPrReferenceSource: {
      outputAndFinalScan: "full-available-terminal-output",
      title: "full-user-instruction",
    },
    titleIncludesContextualRefinementFlag: true,
  },
};

test("Peon preview waits for the saved selection to finish restoring", async () => {
  const restore = Promise.withResolvers<void>();
  const f = fixture(peonPreview);
  f.restoring(restore.promise);
  const preview = f.invoke("get-peon-disclosure");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(f.calls.length, 0);
  restore.resolve();
  assert.deepEqual(await preview, peonPreview);
  assert.equal(f.calls.length, 1);
});

test("Peon preview never queries a workspace replaced during restore", async () => {
  const restore = Promise.withResolvers<void>();
  const f = fixture(peonPreview);
  f.restoring(restore.promise);
  const preview = f.invoke("get-peon-disclosure");
  f.stale();
  restore.resolve();
  await assert.rejects(preview, /Sidecar changed/);
  assert.equal(f.calls.length, 0);
});

test("peon disclosure preview uses fixed desktop-private GET transport and strips extra fields", async () => {
  const f = fixture({
    ...peonPreview,
    transportFingerprint: "opaque-digest-must-not-leak",
    rawPrompt: "private-prompt",
    approvalToken: "forged-token",
    contextLimits: {
      ...peonPreview.contextLimits,
      extra: "ignored",
      derivedPrReferenceSource: { ...peonPreview.contextLimits.derivedPrReferenceSource, leaked: "ignored" },
    },
  });
  // Renderer cannot inject workspace, model, or endpoint parameters.
  const result = await f.invoke("get-peon-disclosure", {
    workspace: "/evil",
    model: "evil-model",
    endpoint: "https://evil.invalid",
  });
  assert.deepEqual(result, peonPreview);
  assert.equal(f.calls.length, 1);
  assert.equal(f.calls[0].url, "http://127.0.0.1:1234/settings/privacy/peon-disclosure");
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-open-plan-token"), "synthetic-desktop-token");
  assert.equal(f.calls[0].init?.method, "GET");
  assert.equal(f.calls[0].init?.body, undefined);
  assert.equal(f.calls[0].init?.redirect, "error");
  assert.equal(f.calls[0].init?.cache, "no-store");
  assert.equal(f.queued(), 0);
});

test("peon disclosure preview and review accept CLI providers with null endpoint while enforcing Ollama origin invariant", async () => {
  const cliPreview = {
    ...peonPreview,
    provider: "codex",
    model: "gpt-5.4",
    endpoint: null,
  };
  const previewFixture = fixture({
    ...cliPreview,
    transportFingerprint: "must-be-stripped",
  });
  assert.deepEqual(await previewFixture.invoke("get-peon-disclosure"), cliPreview);

  const cliReview = {
    ...cliPreview,
    state: "review-ready" as const,
    expectedRevision: revision,
    reviewToken: recoveryToken,
  };
  const reviewFixture = fixture({
    ...cliReview,
    transportFingerprint: "must-be-stripped",
  });
  assert.deepEqual(await reviewFixture.invoke("prepare-peon-disclosure-review"), cliReview);
});

test("peon disclosure preview rejects malformed shapes, non-canonical endpoints, and HTTP/size/generation failures", async () => {
  for (const invalid of [
    { ...peonPreview, state: "stored" },
    { ...peonPreview, dispatchIntegration: "not-integrated" },
    { ...peonPreview, purpose: "taskmaster_manual" },
    { ...peonPreview, provider: "codex" },
    { ...peonPreview, provider: "", endpoint: null },
    { ...peonPreview, provider: "bad\nprovider", endpoint: null },
    { ...peonPreview, endpoint: null },
    { ...peonPreview, endpoint: "http://127.0.0.1:11434/" },
    { ...peonPreview, endpoint: "http://127.0.0.1:11434?" },
    { ...peonPreview, endpoint: "https://user:secret@example.invalid" },
    { ...peonPreview, workspace: "/bad\u0007workspace" },
    { ...peonPreview, model: "bad\nmodel" },
    { ...peonPreview, execution: "invalid" },
    { ...peonPreview, automatic: false },
    { ...peonPreview, context: "workflow" },
    { ...peonPreview, disclosureVersion: 0 },
    { ...peonPreview, terminalMayContainPrivateContent: false },
    { ...peonPreview, contextLimits: { ...peonPreview.contextLimits, outputPrefixMaxScalars: 0 } },
    { ...peonPreview, contextLimits: { ...peonPreview.contextLimits, titleIncludesContextualRefinementFlag: false } },
    {
      ...peonPreview,
      contextLimits: {
        ...peonPreview.contextLimits,
        derivedPrReferenceSource: { outputAndFinalScan: "other", title: "full-user-instruction" },
      },
    },
    {
      ...peonPreview,
      contextLimits: {
        ...peonPreview.contextLimits,
        derivedPrReferenceSource: { outputAndFinalScan: "full-available-terminal-output", title: "other" },
      },
    },
  ]) {
    await assert.rejects(fixture(invalid).invoke("get-peon-disclosure"), /Invalid Peon disclosure response/);
  }

  for (const status of [409, 503]) {
    await assert.rejects(
      fixture(new Response("raw-sidecar-secret-body", { status })).invoke("get-peon-disclosure"),
      (err: unknown) => err instanceof Error && err.message.includes(String(status)) && !err.message.includes("raw-sidecar-secret-body"),
    );
  }
  await assert.rejects(fixture(new Response("x".repeat(2 * 1024 * 1024 + 1))).invoke("get-peon-disclosure"), /too large/);

  const inFlight = fixture(peonPreview, "fetch");
  await assert.rejects(inFlight.invoke("get-peon-disclosure"), /Sidecar changed/);
  const aborted = fixture(peonPreview);
  aborted.abort.abort();
  await assert.rejects(aborted.invoke("get-peon-disclosure"), /Sidecar changed/);
  assert.equal(aborted.calls.length, 0);

  let streamingFixture: ReturnType<typeof fixture>;
  let streamCancelled = false;
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      streamingFixture.stale();
      controller.enqueue(new TextEncoder().encode(JSON.stringify(peonPreview)));
    },
    cancel() { streamCancelled = true; },
  }, { highWaterMark: 0 });
  streamingFixture = fixture(new Response(body));
  await assert.rejects(streamingFixture.invoke("get-peon-disclosure"), /Sidecar changed/);
  assert.equal(streamCancelled, true);
});

test("internal Peon preference revoke uses the observed revision and requires a committed denial", async () => {
  const calls: RequestInit[] = [];
  const abort = new AbortController();
  let stale = false;
  const context = {
    port: 1234, token: "synthetic-desktop-token", signal: abort.signal,
    assertCurrent: () => { if (stale) throw Error("Sidecar changed"); },
  };
  const fetcher = async (url: string, init?: RequestInit) => {
    assert.equal(url, "http://127.0.0.1:1234/settings/privacy/authority");
    assert.equal(new Headers(init?.headers).get("x-orkworks-open-plan-token"), context.token);
    assert.equal(init?.redirect, "error");
    calls.push(init!);
    return new Response(JSON.stringify(init?.method === "POST" ? mutated : stored));
  };
  await revokePeonBeforePreferenceChange(context, fetcher);
  assert.deepEqual(calls.map(call => call.method), ["GET", "POST"]);
  assert.deepEqual(JSON.parse(calls[1].body as string), { action: "revokePeon", expectedRevision: null });

  await assert.rejects(revokePeonBeforePreferenceChange(context, async (_url, init) =>
    init?.method === "POST" ? new Response("", { status: 409 }) : new Response(JSON.stringify(stored))), /409/);
  await assert.rejects(revokePeonBeforePreferenceChange(context, async (_url, init) =>
    new Response(JSON.stringify(init?.method === "POST" ? { ...mutated, locallyDenied: true } : stored))), /durably revoked/);
  await assert.rejects(revokePeonBeforePreferenceChange(context, async () => {
    stale = true;
    return new Response(JSON.stringify(stored));
  }), /Sidecar changed/);
});

const reviewToken = Array.from({ length: 32 }, (_, i) => (i * 7 + 3) & 0xff);
const peonReview = {
  ...peonPreview,
  state: "review-ready" as const,
  expectedRevision: null as number[] | null,
  reviewToken,
};

test("peon disclosure review uses fixed desktop-private POST transport, queues behind settings writes, and strips extra fields", async () => {
  const f = fixture({
    ...peonReview,
    expectedRevision: revision,
    transportFingerprint: "opaque-digest-must-not-leak",
    directoryFingerprint: "dir-digest-must-not-leak",
    rawPrompt: "private-prompt",
    contextLimits: {
      ...peonReview.contextLimits,
      extra: "ignored",
      derivedPrReferenceSource: { ...peonReview.contextLimits.derivedPrReferenceSource, leaked: "ignored" },
    },
  });
  // Renderer cannot inject workspace, model, endpoint, or revision parameters.
  const result = await f.invoke("prepare-peon-disclosure-review", {
    workspace: "/evil",
    model: "evil-model",
    endpoint: "https://evil.invalid",
  });
  assert.deepEqual(result, { ...peonReview, expectedRevision: revision });
  assert.equal(f.calls.length, 1);
  assert.equal(f.queued(), 1);
  assert.equal(f.calls[0].url, "http://127.0.0.1:1234/settings/privacy/peon-disclosure/review");
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-claude-policy"), "1");
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-open-plan-token"), "synthetic-desktop-token");
  assert.equal(new Headers(f.calls[0].init?.headers).get("content-type"), "application/json");
  assert.equal(f.calls[0].init?.method, "POST");
  assert.equal(f.calls[0].init?.body, "{}");
  assert.equal(f.calls[0].init?.redirect, "error");
  assert.equal(f.calls[0].init?.cache, "no-store");
  assert.ok(f.calls[0].init?.signal instanceof AbortSignal);

  // Null expectedRevision is valid for an empty never-published authority store.
  const emptyReview = await fixture(peonReview).invoke("prepare-peon-disclosure-review");
  assert.deepEqual(emptyReview, peonReview);
});

test("peon disclosure review rejects malformed responses, HTTP/size failures, and stale or aborted generations", async () => {
  const sparseToken = [...reviewToken];
  delete sparseToken[0];
  const sparseRev = [...revision];
  delete sparseRev[0];
  for (const invalid of [
    { ...peonReview, state: "preview-only" },
    { ...peonReview, state: "stored" },
    { ...peonReview, dispatchIntegration: "not-integrated" },
    { ...peonReview, expectedRevision: undefined },
    { ...peonReview, expectedRevision: [1, 2, 3] },
    { ...peonReview, expectedRevision: sparseRev },
    { ...peonReview, reviewToken: Array(31).fill(1) },
    { ...peonReview, reviewToken: Array(32).fill(256) },
    { ...peonReview, reviewToken: sparseToken },
    { ...peonReview, endpoint: "http://127.0.0.1:11434/" },
    { ...peonReview, workspace: "/bad\u0007workspace" },
  ]) {
    await assert.rejects(
      fixture(invalid).invoke("prepare-peon-disclosure-review"),
      /Invalid Peon disclosure review response/,
    );
  }

  for (const status of [409, 503]) {
    await assert.rejects(
      fixture(new Response("raw-sidecar-secret-body", { status })).invoke("prepare-peon-disclosure-review"),
      (err: unknown) => err instanceof Error && err.message.includes(String(status)) && !err.message.includes("raw-sidecar-secret-body"),
    );
  }
  await assert.rejects(
    fixture(new Response("x".repeat(2 * 1024 * 1024 + 1))).invoke("prepare-peon-disclosure-review"),
    /too large/,
  );

  const queuedStale = fixture(peonReview, "queue");
  await assert.rejects(queuedStale.invoke("prepare-peon-disclosure-review"), /Sidecar changed/);
  assert.equal(queuedStale.calls.length, 0);

  const inFlightStale = fixture(peonReview, "fetch");
  await assert.rejects(inFlightStale.invoke("prepare-peon-disclosure-review"), /Sidecar changed/);

  const aborted = fixture(peonReview);
  aborted.abort.abort();
  await assert.rejects(aborted.invoke("prepare-peon-disclosure-review"), /Sidecar changed/);
  assert.equal(aborted.calls.length, 0);

  let streamingFixture: ReturnType<typeof fixture>;
  let streamCancelled = false;
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      streamingFixture.stale();
      controller.enqueue(new TextEncoder().encode(JSON.stringify(peonReview)));
    },
    cancel() { streamCancelled = true; },
  }, { highWaterMark: 0 });
  streamingFixture = fixture(new Response(body));
  await assert.rejects(streamingFixture.invoke("prepare-peon-disclosure-review"), /Sidecar changed/);
  assert.equal(streamCancelled, true);
});

test("approvePeon mutation accepts only observed revision and 32-byte reviewToken and rejects extra fields", async () => {
  const f = fixture();
  const validNull = { action: "approvePeon", expectedRevision: null, reviewToken };
  assert.deepEqual(await f.invoke("mutate-privacy-authority", validNull), mutated);
  assert.equal(f.queued(), 1);
  assert.deepEqual(JSON.parse(f.calls[0].init?.body as string), validNull);

  const validRev = { action: "approvePeon", expectedRevision: [...revision], reviewToken: [...reviewToken] };
  assert.deepEqual(await f.invoke("mutate-privacy-authority", validRev), mutated);
  assert.equal(f.queued(), 2);
  assert.deepEqual(JSON.parse(f.calls[1].init?.body as string), { action: "approvePeon", expectedRevision: revision, reviewToken });

  // Verify defensive copying: mutating caller arrays after enqueue cannot alter the serialized request.
  let releaseQueue!: () => void;
  const queuedGate = new Promise<void>(resolve => { releaseQueue = resolve; });
  const copyCalls: string[] = [];
  const copyHandlers = new Map<string, (event: unknown, ...args: unknown[]) => Promise<unknown>>();
  installPrivacyAuthorityIpc({
    handle: (name, handler) => copyHandlers.set(name, handler),
    assertPeonSettingsRestored: () => {},
    pendingPeonRestore: () => undefined,
    withReady: async (op) => op({ port: 1234, token: "tok", signal: new AbortController().signal, assertCurrent: () => {} }),
    enqueueSettingsWrite: async (op) => { await queuedGate; return op(); },
    fetcher: async (_url, init) => { copyCalls.push(init?.body as string); return new Response(JSON.stringify(mutated)); },
  });
  const mutableRev = [...revision];
  const mutableTok = [...reviewToken];
  const inFlightCopy = copyHandlers.get("mutate-privacy-authority")!(undefined, { action: "approvePeon", expectedRevision: mutableRev, reviewToken: mutableTok });
  mutableRev[0] = 255;
  mutableTok[0] = 255;
  releaseQueue();
  await inFlightCopy;
  assert.deepEqual(JSON.parse(copyCalls[0]), { action: "approvePeon", expectedRevision: revision, reviewToken });

  const sparseToken = [...reviewToken];
  delete sparseToken[2];
  const sparseRev = [...revision];
  delete sparseRev[1];
  for (const invalid of [
    { action: "approvePeon", reviewToken },
    { action: "approvePeon", expectedRevision: null },
    { action: "approvePeon", expectedRevision: [1], reviewToken },
    { action: "approvePeon", expectedRevision: Array(16).fill(0), reviewToken },
    { action: "approvePeon", expectedRevision: sparseRev, reviewToken },
    { action: "approvePeon", expectedRevision: null, reviewToken: Array(31).fill(1) },
    { action: "approvePeon", expectedRevision: null, reviewToken: Array(32).fill(256) },
    { action: "approvePeon", expectedRevision: null, reviewToken: sparseToken },
    { action: "approvePeon", expectedRevision: null, reviewToken, workspace: "/evil" },
    { action: "approvePeon", expectedRevision: null, reviewToken, provider: "ollama" },
    { action: "approvePeon", expectedRevision: null, reviewToken, model: "evil-model" },
    { action: "approvePeon", expectedRevision: null, reviewToken, endpoint: "http://127.0.0.1:11434" },
  ]) {
    await assert.rejects(f.invoke("mutate-privacy-authority", invalid), /Invalid privacy authority request/);
  }
  assert.equal(f.calls.length, 2);
});

test("pending settings recovery blocks review and approval but not authority inspection or revoke", async () => {
  const f = fixture(undefined, undefined, () => { throw Error("Settings recovery required"); });
  await assert.rejects(f.invoke("prepare-peon-disclosure-review"), /Settings recovery required/);
  await assert.rejects(f.invoke("mutate-privacy-authority", { action: "approvePeon", expectedRevision: null, reviewToken: Array(32).fill(7) }), /Settings recovery required/);
  assert.equal(f.calls.length, 0);
  assert.deepEqual(await f.invoke("get-privacy-authority"), stored);
  assert.deepEqual(await f.invoke("mutate-privacy-authority", { action: "revokeAll", expectedRevision: null }), mutated);
  assert.equal(f.calls.length, 2);
});

const taskmasterManualLimits = {
  maxWorkflowObservations: 128,
  maxProposedRecommendations: 16,
  includesRollupSnapshots: true,
  maxRollupInputBytes: 131072,
  repositoryFilesEnabled: true,
  maxFiles: 32,
  maxSingleFileBytes: 65536,
  maxRangeBytes: 8192,
  maxRanges: 32,
  maxTotalBytes: 65536,
  maxDepth: 5,
  maxPaths: 2000,
  maxCatalogPaths: 512,
  maxCatalogBytes: 16384,
};
const taskmasterBackgroundLimits = {
  maxWorkflowObservations: 16,
  maxProposedRecommendations: 16,
  includesRollupSnapshots: true,
  maxRollupInputBytes: 131072,
  repositoryFilesEnabled: true,
  maxFiles: 32,
  maxSingleFileBytes: 8192,
  maxRangeBytes: 8192,
  maxRanges: 32,
  maxTotalBytes: 65536,
  maxDepth: 5,
  maxPaths: 2000,
  maxCatalogPaths: 0,
  maxCatalogBytes: 0,
};
const taskmasterObsOnlyLimits = {
  maxWorkflowObservations: 16,
  maxProposedRecommendations: 16,
  includesRollupSnapshots: true,
  maxRollupInputBytes: 131072,
  repositoryFilesEnabled: false,
  maxFiles: 0,
  maxSingleFileBytes: 0,
  maxRangeBytes: 0,
  maxRanges: 0,
  maxTotalBytes: 0,
  maxDepth: 0,
  maxPaths: 0,
  maxCatalogPaths: 0,
  maxCatalogBytes: 0,
};
const taskmasterManualDisclosure = {
  purpose: "taskmaster_manual",
  automatic: false,
  provider: "ollama",
  model: "qwen-tm",
  endpoint: "http://127.0.0.1:11435",
  execution: "unknown",
  context: "source_code",
  exclusions: ["private.md"],
  disclosureVersion: 1,
  includesSignedReferenceKnowledge: true,
  existingWorkflowApprovalGatesRetained: true,
  contextLimits: taskmasterManualLimits,
};
const taskmasterBackgroundDisclosure = {
  purpose: "taskmaster_background",
  automatic: true,
  provider: "ollama",
  model: "qwen-tm",
  endpoint: "http://127.0.0.1:11435",
  execution: "unknown",
  context: "workflow",
  exclusions: ["private.md"],
  disclosureVersion: 1,
  includesSignedReferenceKnowledge: true,
  existingWorkflowApprovalGatesRetained: true,
  contextLimits: taskmasterBackgroundLimits,
};
const taskmasterPreview = {
  state: "preview-only",
  dispatchIntegration: "active",
  workspace: "/tm-workspace",
  manual: taskmasterManualDisclosure,
  background: taskmasterBackgroundDisclosure,
};
const taskmasterManualReview = {
  state: "review-ready",
  dispatchIntegration: "active",
  workspace: "/tm-workspace",
  ...taskmasterManualDisclosure,
  expectedRevision: revision,
  reviewToken,
};
const taskmasterBackgroundReview = {
  state: "review-ready",
  dispatchIntegration: "active",
  workspace: "/tm-workspace",
  ...taskmasterBackgroundDisclosure,
  expectedRevision: null,
  reviewToken,
};

test("taskmaster disclosure preview uses fixed desktop-main route, validates exact bounds, and fails closed", async () => {
  const f = fixture(taskmasterPreview);
  const result = await f.invoke("get-taskmaster-disclosure", { workspace: "/ignored" });
  assert.deepEqual(result, taskmasterPreview);
  assert.equal(f.queued(), 0);
  assert.equal(f.calls.length, 1);
  assert.equal(f.calls[0].url, "http://127.0.0.1:1234/settings/privacy/taskmaster-disclosure");
  assert.equal(f.calls[0].init?.method, "GET");
  assert.equal(f.calls[0].init?.body, undefined);
  assert.equal(f.calls[0].init?.redirect, "error");
  assert.equal(f.calls[0].init?.cache, "no-store");
  assert.deepEqual(f.calls[0].init?.headers, {
    "x-orkworks-open-plan-token": "synthetic-desktop-token", "x-orkworks-codex-policy": "1", "x-orkworks-claude-policy": "1",
  });

  // Background disabled (background: null) and session_observations (zero repo/catalog bounds) are valid.
  const manualOnly = {
    ...taskmasterPreview,
    manual: { ...taskmasterManualDisclosure, context: "session_observations", contextLimits: taskmasterObsOnlyLimits },
    background: null,
  };
  assert.deepEqual(await fixture(manualOnly).invoke("get-taskmaster-disclosure"), manualOnly);

  for (const invalid of [
    null,
    { ...taskmasterPreview, state: "stored" },
    { ...taskmasterPreview, dispatchIntegration: "not-integrated" },
    { ...taskmasterPreview, dispatchIntegration: "integrated" },
    { ...taskmasterPreview, manual: null, background: null },
    { ...taskmasterPreview, extraField: true },
    { ...taskmasterPreview, reviewToken },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, automatic: true } },
    { ...taskmasterPreview, background: { ...taskmasterBackgroundDisclosure, automatic: false } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, purpose: "taskmaster_background" } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, provider: "codex" } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, endpoint: "http://127.0.0.1:11435/" } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, context: "peon_terminal" } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, includesSignedReferenceKnowledge: false } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, existingWorkflowApprovalGatesRetained: false } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, context: "session_observations", contextLimits: taskmasterManualLimits } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, context: "session_observations", contextLimits: { ...taskmasterObsOnlyLimits, maxFiles: 1 } } },
    { ...taskmasterPreview, background: { ...taskmasterBackgroundDisclosure, contextLimits: { ...taskmasterBackgroundLimits, maxCatalogPaths: 1 } } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, contextLimits: { ...taskmasterManualLimits, extra: 1 } } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, exclusions: Array(65).fill("a.md") } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, exclusions: ["bad\npath"] } },
  ]) {
    await assert.rejects(fixture(invalid).invoke("get-taskmaster-disclosure"), /Invalid Taskmaster disclosure response/);
  }

  for (const status of [409, 503]) {
    await assert.rejects(
      fixture(new Response("raw-sidecar-secret-body", { status })).invoke("get-taskmaster-disclosure"),
      (err: unknown) => err instanceof Error && err.message.includes(String(status)) && !err.message.includes("raw-sidecar-secret-body"),
    );
  }
  await assert.rejects(
    fixture(new Response("x".repeat(2 * 1024 * 1024 + 1))).invoke("get-taskmaster-disclosure"),
    /too large/,
  );

  const inFlightStale = fixture(taskmasterPreview, "fetch");
  await assert.rejects(inFlightStale.invoke("get-taskmaster-disclosure"), /Sidecar changed/);
  const aborted = fixture(taskmasterPreview);
  aborted.abort.abort();
  await assert.rejects(aborted.invoke("get-taskmaster-disclosure"), /Sidecar changed/);
  assert.equal(aborted.calls.length, 0);
});

test("prepare-taskmaster-disclosure-review validates purpose strictly, queues behind settings writes, parses review challenge, and ignores Peon recovery gate", async () => {
  const f = fixture(taskmasterManualReview, undefined, () => { throw Error("Settings recovery required"); });
  const manualResult = await f.invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual");
  assert.deepEqual(manualResult, taskmasterManualReview);
  assert.equal(f.queued(), 1);
  assert.equal(f.calls.length, 1);
  assert.equal(f.calls[0].url, "http://127.0.0.1:1234/settings/privacy/taskmaster-disclosure/review");
  assert.equal(f.calls[0].init?.method, "POST");
  assert.deepEqual(f.calls[0].init?.headers, {
    "x-orkworks-open-plan-token": "synthetic-desktop-token",
    "x-orkworks-claude-policy": "1",
    "Content-Type": "application/json",
  });
  assert.deepEqual(JSON.parse(f.calls[0].init?.body as string), { purpose: "taskmaster_manual" });
  assert.equal(f.calls[0].init?.redirect, "error");
  assert.equal(f.calls[0].init?.cache, "no-store");

  const bgResult = await fixture(taskmasterBackgroundReview).invoke("prepare-taskmaster-disclosure-review", "taskmaster_background");
  assert.deepEqual(bgResult, taskmasterBackgroundReview);

  for (const badArg of [undefined, null, "", "peon", { purpose: "taskmaster_manual" }, 42]) {
    await assert.rejects(f.invoke("prepare-taskmaster-disclosure-review", badArg), /Invalid Taskmaster disclosure review request/);
  }
  assert.equal(f.calls.length, 1);

  for (const invalid of [
    null,
    { ...taskmasterManualReview, state: "preview-only" },
    { ...taskmasterManualReview, dispatchIntegration: "not-integrated" },
    { ...taskmasterManualReview, purpose: "taskmaster_background", automatic: true },
    { ...taskmasterManualReview, expectedRevision: [1, 2, 3] },
    { ...taskmasterManualReview, reviewToken: Array(31).fill(1) },
    { ...taskmasterManualReview, extraKey: true },
  ]) {
    await assert.rejects(
      fixture(invalid).invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"),
      /Invalid Taskmaster disclosure review response/,
    );
  }

  for (const status of [409, 503]) {
    await assert.rejects(
      fixture(new Response("raw-review-secret", { status })).invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"),
      (err: unknown) => err instanceof Error && err.message.includes(String(status)) && !err.message.includes("raw-review-secret"),
    );
  }
  await assert.rejects(
    fixture(new Response("x".repeat(2 * 1024 * 1024 + 1))).invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"),
    /too large/,
  );

  const staleQueue = fixture(taskmasterManualReview, "queue");
  await assert.rejects(staleQueue.invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"), /Sidecar changed/);
  assert.equal(staleQueue.calls.length, 0);
  const staleFetch = fixture(taskmasterManualReview, "fetch");
  await assert.rejects(staleFetch.invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"), /Sidecar changed/);
  const aborted = fixture(taskmasterManualReview);
  aborted.abort.abort();
  await assert.rejects(aborted.invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"), /Sidecar changed/);
  assert.equal(aborted.calls.length, 0);
});

test("approveTaskmasterManual and approveTaskmasterBackground enforce strict allowlist and ignore Peon settings recovery gate", async () => {
  const f = fixture(mutated, undefined, () => { throw Error("Settings recovery required"); });
  const manualReq = { action: "approveTaskmasterManual", expectedRevision: [...revision], reviewToken: [...reviewToken] };
  assert.deepEqual(await f.invoke("mutate-privacy-authority", manualReq), mutated);
  assert.deepEqual(JSON.parse(f.calls[0].init?.body as string), { action: "approveTaskmasterManual", expectedRevision: revision, reviewToken });

  const bgReq = { action: "approveTaskmasterBackground", expectedRevision: null, reviewToken: [...reviewToken] };
  assert.deepEqual(await f.invoke("mutate-privacy-authority", bgReq), mutated);
  assert.deepEqual(JSON.parse(f.calls[1].init?.body as string), { action: "approveTaskmasterBackground", expectedRevision: null, reviewToken });

  for (const action of ["approveTaskmasterManual", "approveTaskmasterBackground"]) {
    for (const invalid of [
      { action, reviewToken },
      { action, expectedRevision: null },
      { action, expectedRevision: [1], reviewToken },
      { action, expectedRevision: null, reviewToken: Array(31).fill(1) },
      { action, expectedRevision: null, reviewToken, workspace: "/evil" },
      { action, expectedRevision: null, reviewToken, model: "evil" },
      { action, expectedRevision: null, reviewToken, context: "source_code" },
      { action, expectedRevision: null, reviewToken, exclusions: [] },
    ]) {
      await assert.rejects(f.invoke("mutate-privacy-authority", invalid), /Invalid privacy authority request/);
    }
  }
  assert.equal(f.calls.length, 2);
});

const taskmasterCliManualLimits = {
  mode: "cli_read_only" as const,
  reasoningEffort: "medium" as string | null,
  maxWorkflowObservations: 10,
  maxObservationDescriptionChars: 240,
  maxObservationEvidenceChars: 300,
  embeddedBrainPageBudgetBytes: 153600,
  maxBackgroundRunsPerDay: 0,
  backgroundCooldownMinutes: 0,
  cliDirectReadOnlyRepositoryInspection: true as const,
  sidecarFileCapsEnforced: false as const,
};
const taskmasterCliBackgroundLimits = {
  ...taskmasterCliManualLimits,
  maxBackgroundRunsPerDay: 4,
  backgroundCooldownMinutes: 60,
};
const taskmasterCliManualDisclosure = {
  purpose: "taskmaster_manual" as const,
  automatic: false,
  provider: "codex",
  model: "gpt-5.4",
  endpoint: null,
  execution: "unknown" as const,
  context: "source_code" as const,
  exclusions: [] as string[],
  disclosureVersion: 2,
  includesSignedReferenceKnowledge: true as const,
  existingWorkflowApprovalGatesRetained: true as const,
  contextLimits: taskmasterCliManualLimits,
};
const taskmasterCliBackgroundDisclosure = {
  purpose: "taskmaster_background" as const,
  automatic: true,
  provider: "codex",
  model: "gpt-5.4",
  endpoint: null,
  execution: "unknown" as const,
  context: "source_code" as const,
  exclusions: [] as string[],
  disclosureVersion: 2,
  includesSignedReferenceKnowledge: true as const,
  existingWorkflowApprovalGatesRetained: true as const,
  contextLimits: taskmasterCliBackgroundLimits,
};

test("taskmaster disclosure preview and review accept CLI Brain analysis routes with null endpoint and reject invalid CLI bounds", async () => {
  const cliPreview = {
    state: "preview-only" as const,
    dispatchIntegration: "active" as const,
    workspace: "/tm-cli-workspace",
    manual: taskmasterCliManualDisclosure,
    background: taskmasterCliBackgroundDisclosure,
  };
  assert.deepEqual(await fixture(cliPreview).invoke("get-taskmaster-disclosure"), cliPreview);

  const claudeManualOnly = {
    ...cliPreview,
    manual: {
      ...taskmasterCliManualDisclosure,
      provider: "claude-code",
      model: "claude-sonnet-4-6",
      contextLimits: { ...taskmasterCliManualLimits, reasoningEffort: null },
    },
    background: null,
  };
  assert.deepEqual(await fixture(claudeManualOnly).invoke("get-taskmaster-disclosure"), claudeManualOnly);

  const cliManualReview = {
    state: "review-ready" as const,
    dispatchIntegration: "active" as const,
    workspace: "/tm-cli-workspace",
    ...taskmasterCliManualDisclosure,
    expectedRevision: revision,
    reviewToken,
  };
  assert.deepEqual(
    await fixture(cliManualReview).invoke("prepare-taskmaster-disclosure-review", "taskmaster_manual"),
    cliManualReview,
  );

  for (const invalid of [
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, endpoint: "http://127.0.0.1:11435" } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, provider: "other-cli" } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, context: "workflow" } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, exclusions: ["secret.txt"] } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, disclosureVersion: 1 } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, contextLimits: { ...taskmasterCliManualLimits, sidecarFileCapsEnforced: true } } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, contextLimits: { ...taskmasterCliManualLimits, maxBackgroundRunsPerDay: 4 } } },
    { ...cliPreview, background: { ...taskmasterCliBackgroundDisclosure, contextLimits: { ...taskmasterCliBackgroundLimits, maxBackgroundRunsPerDay: 0 } } },
    { ...cliPreview, manual: { ...taskmasterCliManualDisclosure, contextLimits: { ...taskmasterCliManualLimits, reasoningEffort: "bad\neffort" } } },
    { ...taskmasterPreview, manual: { ...taskmasterManualDisclosure, endpoint: null } },
  ]) {
    await assert.rejects(fixture(invalid).invoke("get-taskmaster-disclosure"), /Invalid Taskmaster disclosure response/);
  }
});

test("Peon-affecting authority changes invalidate the local capture at dispatch", async () => {
  const f = fixture();
  for (const request of [
    { action: "revokeAll", expectedRevision: null },
    { action: "revokeGrant", expectedRevision: revision, grantRevision: revision },
    { action: "recoverPending", pendingId },
    { action: "recoverCorrupt", recoveryToken },
    { action: "approvePeon", expectedRevision: null, reviewToken: recoveryToken },
  ]) {
    await f.invoke("mutate-privacy-authority", request);
    assert.deepEqual(f.dispatchOrder.splice(0), ["invalidate capture", "request"]);
  }
  await f.invoke("mutate-privacy-authority", { action: "approveTaskmasterManual", expectedRevision: null, reviewToken: recoveryToken });
  assert.deepEqual(f.dispatchOrder, ["request"]);
  const stale = fixture(undefined, "queue");
  await assert.rejects(stale.invoke("mutate-privacy-authority", { action: "revokeAll", expectedRevision: null }), /Sidecar changed/);
  assert.deepEqual(stale.dispatchOrder, []);
});

test("private previews pass bounded authorization results only", async () => {
  const peon = {...peonPreview, authorization:"changed"};
  assert.deepEqual(await fixture(peon).invoke("get-peon-disclosure"), peon);
  const tm = {...taskmasterPreview, manualAuthorization:"authorized", backgroundAuthorization:"missing"};
  assert.deepEqual(await fixture(tm).invoke("get-taskmaster-disclosure"), tm);
  await assert.rejects(fixture({...peon, authorization:"secret"}).invoke("get-peon-disclosure"), /Invalid Peon/);
  await assert.rejects(fixture({...tm, manualAuthorization:true}).invoke("get-taskmaster-disclosure"), /Invalid Taskmaster/);
});

test("workspace notice groups only actionable enabled permissions", async () => {
  const { permissionNotice } = await import("../src/privacyAuthority.ts");
  const tm = {...taskmasterPreview, manualAuthorization:"missing", backgroundAuthorization:"changed"};
  assert.equal(permissionNotice({...peonPreview, authorization:"changed"}, tm),
    "Provider approval needed for Peon, Taskmaster on request and automatic Taskmaster.");
  assert.equal(permissionNotice(null, {...tm, background:null}), "Provider approval needed for Taskmaster on request.");
  assert.equal(permissionNotice({...peonPreview, authorization:"authorized"}, null), null);
  assert.equal(permissionNotice({...peonPreview, authorization:"unavailable"}, null), null);
});

test("verified Codex review requires an explicit choice and a matching native result", async () => {
  const raw = { ...peonReview, provider:"codex", endpoint:null, execution:"unknown", disclosureVersion:2, verifiedCodexVersion:"0.179.0" };
  const f=fixture(raw);
  assert.deepEqual(await f.invoke("prepare-peon-disclosure-review",true),raw);
  assert.deepEqual(JSON.parse(f.calls[0].init?.body as string),{trustVerifiedCodexUpdates:true});
  await assert.rejects(fixture(raw).invoke("prepare-peon-disclosure-review"));
  await assert.rejects(fixture(peonReview).invoke("prepare-peon-disclosure-review",true));
  for(const verifiedCodexVersion of ["01.2.3","0.1.1-beta","4294967296.1.2",null]){
    await assert.rejects(fixture({...raw,verifiedCodexVersion}).invoke("prepare-peon-disclosure-review",true));
  }
  await assert.rejects(fixture().invoke("mutate-privacy-authority",{action:"approvePeon",expectedRevision:null,reviewToken:recoveryToken,trustVerifiedCodexUpdates:true}));
});

test("manual and automatic Codex reviews bind only the requested purpose and policy", async () => {
  for (const disclosure of [taskmasterCliManualDisclosure,taskmasterCliBackgroundDisclosure]) {
    const raw = { ...disclosure, state:"review-ready",dispatchIntegration:"active",workspace:"/work",expectedRevision:revision,reviewToken:recoveryToken };
    const offer = {...raw,canTrustCodexUpdates:true};
    const review = {...raw,disclosureVersion:3,verifiedCodexVersion:"0.179.0"};
    const name = "prepare-taskmaster-disclosure-review";
    assert.deepEqual(await fixture(offer).invoke(name,raw.purpose),offer);
    const f = fixture(review);
    assert.deepEqual(await f.invoke(name,raw.purpose,true),review);
    assert.deepEqual(JSON.parse(f.calls[0].init?.body as string),{purpose:raw.purpose,trustVerifiedCodexUpdates:true});
    await assert.rejects(fixture(review).invoke(name,raw.purpose));
    await assert.rejects(fixture(offer).invoke(name,raw.purpose,true));
  }
});

test("only authorized Codex previews can carry a saved policy", async () => {
  const peon = {...peonPreview, provider:"codex", endpoint:null, execution:"unknown",
    authorization:"authorized", codexPolicy:"verified"};
  const f = fixture(peon);
  assert.deepEqual(await f.invoke("get-peon-disclosure"), peon);
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-codex-policy"), "1");
  const tm = {...taskmasterPreview, manual:taskmasterCliManualDisclosure, background:taskmasterCliBackgroundDisclosure,
    manualAuthorization:"authorized", manualCodexPolicy:"verified",
    backgroundAuthorization:"authorized", backgroundCodexPolicy:"exact"};
  assert.deepEqual(await fixture(tm).invoke("get-taskmaster-disclosure"), tm);
  for (const invalid of [{authorization:"missing"}, {codexPolicy:true}, {codexPolicy:null}]) {
    await assert.rejects(fixture({...peon,...invalid}).invoke("get-peon-disclosure"), /Invalid Peon/);
  }
  for (const invalid of [{manualCodexPolicy:"other"}, {background:null}, {manual:taskmasterManualDisclosure}]) {
    await assert.rejects(fixture({...tm,...invalid}).invoke("get-taskmaster-disclosure"), /Invalid Taskmaster/);
  }
});

test("Taskmaster preview allows two sequential checks while retaining sidecar cancellation", async t => {
  const limits: number[] = [];
  t.mock.method(AbortSignal, "timeout", (ms: number) => {
    limits.push(ms);
    return new AbortController().signal;
  });
  const tm = fixture(taskmasterPreview);
  await tm.invoke("get-taskmaster-disclosure");
  await fixture(peonPreview).invoke("get-peon-disclosure");
  assert.deepEqual(limits,[30_000,15_000]);
  tm.abort.abort();
  assert.equal(tm.calls[0].init?.signal?.aborted,true);
  assert.equal(tm.calls.length,1);
});

test("Claude review requests cannot authorize Codex or mix product evidence", async () => {
  const raw={...peonReview,provider:"claude-code",endpoint:null,execution:"unknown",disclosureVersion:2,verifiedClaudeVersion:"2.1.352"};
  const name="prepare-peon-disclosure-review";
  const f=fixture(raw);
  assert.deepEqual(await f.invoke(name,"claude-code"),raw);
  assert.deepEqual(JSON.parse(f.calls[0].init?.body as string),{trustVerifiedClaudeUpdates:true});
  await assert.rejects(fixture(raw).invoke(name,true));
  await assert.rejects(fixture(raw).invoke(name));
  await assert.rejects(fixture({...raw,provider:"codex"}).invoke(name,"claude-code"));
  await assert.rejects(fixture({...raw,verifiedCodexVersion:"1.2.3"}).invoke(name,"claude-code"));
  for (const item of [taskmasterCliManualDisclosure,taskmasterCliBackgroundDisclosure]) {
    const review={...item,provider:"claude-code",state:"review-ready",dispatchIntegration:"active",workspace:"/work",
      expectedRevision:revision,reviewToken:recoveryToken,disclosureVersion:3,verifiedClaudeVersion:"2.1.352"};
    const tm=fixture(review);
    assert.deepEqual(await tm.invoke("prepare-taskmaster-disclosure-review",item.purpose,"claude-code"),review);
    assert.deepEqual(JSON.parse(tm.calls[0].init?.body as string),{purpose:item.purpose,trustVerifiedClaudeUpdates:true});
    await assert.rejects(fixture(review).invoke("prepare-taskmaster-disclosure-review",item.purpose,true));
  }
});

test("Claude update verification failures direct affected uses to Settings",async()=>{
  const {permissionNotice}=await import("../src/privacyAuthority.ts");
  const peon={...peonPreview,provider:"claude-code",endpoint:null,execution:"unknown",authorization:"verification_failed"};
  const f=fixture(peon);
  assert.deepEqual(await f.invoke("get-peon-disclosure"),peon);
  assert.equal(new Headers(f.calls[0].init?.headers).get("x-orkworks-claude-policy"),"1");
  await assert.rejects(fixture({...peon,provider:"codex"}).invoke("get-peon-disclosure"));
  const tm={...taskmasterPreview,manual:{...taskmasterCliManualDisclosure,provider:"claude-code"},background:null,
    manualAuthorization:"verification_failed"};
  assert.deepEqual(await fixture(tm).invoke("get-taskmaster-disclosure"),tm);
  assert.match(permissionNotice(peon,tm)!,/Claude Code.*Peon and Taskmaster on request/);
  const ready={...tm,manualAuthorization:"authorized",manualClaudePolicy:"verified"};
  assert.deepEqual(await fixture(ready).invoke("get-taskmaster-disclosure"),ready);
  await assert.rejects(fixture({...ready,manualCodexPolicy:"exact"}).invoke("get-taskmaster-disclosure"));
});
