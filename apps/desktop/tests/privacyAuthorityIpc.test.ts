import test from "node:test";
import assert from "node:assert/strict";
import { installPrivacyAuthorityIpc, revokePeonBeforePreferenceChange } from "../electron/privacyAuthority.ts";

const revision = Array.from({length: 16}, (_, i) => i === 6 ? 64 : i === 8 ? 128 : i);
const stored = { dispatchIntegration: "not-integrated", state: "stored", revision: null, locallyDenied: false, grants: [] };
const mutated = {...stored, revision};
function fixture(response: unknown = undefined, changeAt?: "queue" | "fetch", assertPeonSettingsRestored = () => {}) {
  const handlers = new Map<string, (event: unknown, ...args: unknown[]) => Promise<unknown>>();
  const calls: { url: string; init?: RequestInit }[] = [];
  const abort = new AbortController();
  let current = true;
  let queued = 0;
  installPrivacyAuthorityIpc({
    handle: (name, handler) => handlers.set(name, handler),
    assertPeonSettingsRestored,
    withReady: async (operation) => operation({ port: 1234, token: "synthetic-desktop-token", signal: abort.signal, assertCurrent: () => { if (!current) throw Error("Sidecar changed"); } }),
    enqueueSettingsWrite: async (operation) => { queued++; if (changeAt === "queue") current = false; return operation(); },
    fetcher: async (url, init) => { calls.push({url,init}); if (changeAt === "fetch") current = false; return response instanceof Response ? response : new Response(JSON.stringify(response === undefined ? (init?.method === "POST" ? mutated : stored) : response)); },
  });
  return { handlers, calls, abort, stale: () => { current = false; }, queued: () => queued,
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
  await assert.rejects(fixture({...view, grants: [grant, grant]}).invoke("get-privacy-authority"), /Invalid privacy authority response/);
  for (const recovery of [{ dispatchIntegration: "not-integrated", state:"recovery-required", pendingId }, {dispatchIntegration:"not-integrated",state:"corrupt",recoveryToken }]) {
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
  await assert.rejects(fixture({dispatchIntegration:"not-integrated",state:"recovery-required",pendingId}).invoke("mutate-privacy-authority", action), /Invalid privacy authority response/);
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
  dispatchIntegration: "not-integrated",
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

test("peon disclosure preview rejects malformed shapes, non-canonical endpoints, and HTTP/size/generation failures", async () => {
  for (const invalid of [
    { ...peonPreview, state: "stored" },
    { ...peonPreview, dispatchIntegration: "active" },
    { ...peonPreview, purpose: "taskmaster_manual" },
    { ...peonPreview, provider: "codex" },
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
    { ...peonReview, dispatchIntegration: "active" },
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
