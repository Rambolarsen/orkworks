import test from "node:test";
import assert from "node:assert/strict";
import {
  createPeonSelectionTransaction,
  peonErrorFromBody,
  StaleGenerationError,
  type PeonSelectionTransport,
  type PeonVerificationRequest,
} from "../electron/peonSelectionTransaction.ts";

const verificationResponse = (generation: number) => ({
  ok: true,
  provider: "opencode" as const,
  capabilities: { connectivity: true, modelDiscovery: true, providerDefault: true, testInference: true },
  models: ["some-model"],
  ollamaBaseUrl: null,
  generation,
});

function transportWithVerify(
  verifyImpl: (request: PeonVerificationRequest) => Promise<unknown>,
): PeonSelectionTransport {
  return {
    verify: async (request) => (await verifyImpl(request)) as Awaited<ReturnType<PeonSelectionTransport["verify"]>>,
    discover: async () => [],
    apply: async () => {
      throw new Error("apply should not be called");
    },
    getApplied: async () => {
      throw new Error("getApplied should not be called");
    },
  };
}

test("verify retries once with a resynced generation after a stale-generation rejection", async () => {
  const requestedGenerations: number[] = [];
  const transaction = createPeonSelectionTransaction(
    transportWithVerify(async (request) => {
      requestedGenerations.push(request.generation);
      if (requestedGenerations.length === 1) {
        throw new StaleGenerationError("stale", 999001);
      }
      return verificationResponse(request.generation);
    }),
  );

  const result = await transaction.verify("opencode");

  assert.deepEqual(requestedGenerations, [1, 999002]);
  assert.equal(result.generation, 999002);
});

test("verify does not retry for non-stale errors", async () => {
  const requestedGenerations: number[] = [];
  const transaction = createPeonSelectionTransaction(
    transportWithVerify(async (request) => {
      requestedGenerations.push(request.generation);
      throw new Error("provider failed");
    }),
  );

  await assert.rejects(() => transaction.verify("opencode"), /provider failed/);
  assert.deepEqual(requestedGenerations, [1]);
});

test("verify surfaces the error when the retry is also rejected", async () => {
  const requestedGenerations: number[] = [];
  const transaction = createPeonSelectionTransaction(
    transportWithVerify(async (request) => {
      requestedGenerations.push(request.generation);
      throw new StaleGenerationError("still stale", 999001);
    }),
  );

  await assert.rejects(() => transaction.verify("opencode"), /still stale/);
  assert.equal(requestedGenerations.length, 2);
});

test("verify does not resync or retry when superseded by a newer local verification", async () => {
  let releaseFirst!: () => void;
  const gate = new Promise<void>((resolve) => { releaseFirst = resolve; });
  const requestedGenerations: number[] = [];
  const transaction = createPeonSelectionTransaction(
    transportWithVerify(async (request) => {
      requestedGenerations.push(request.generation);
      if (request.generation === 1) {
        await gate;
        throw new StaleGenerationError("stale", 5);
      }
      return verificationResponse(request.generation);
    }),
  );

  const first = transaction.verify("opencode");
  const second = await transaction.verify("opencode");
  releaseFirst();

  await assert.rejects(() => first, /stale/);
  assert.equal(second.generation, 2);
  assert.deepEqual(requestedGenerations, [1, 2]);
});

test("verify does not retry a stale error without a usable remote generation", async () => {
  const requestedGenerations: number[] = [];
  const transaction = createPeonSelectionTransaction(
    transportWithVerify(async (request) => {
      requestedGenerations.push(request.generation);
      throw new StaleGenerationError("stale", null);
    }),
  );

  await assert.rejects(() => transaction.verify("opencode"), /stale/);
  assert.deepEqual(requestedGenerations, [1]);
});

test("peonErrorFromBody builds a StaleGenerationError from a stale sidecar error body", () => {
  const error = peonErrorFromBody(
    { error: { code: "stale_generation", message: "boom" }, currentGeneration: 999001 },
    "fallback",
  );

  assert.ok(error instanceof StaleGenerationError);
  assert.equal((error as StaleGenerationError).currentGeneration, 999001);
  assert.equal(error.message, "boom");
});

test("peonErrorFromBody builds a plain error for non-stale bodies", () => {
  const error = peonErrorFromBody(
    { error: { code: "provider_failure", message: "boom" }, currentGeneration: 999001 },
    "fallback",
  );

  assert.ok(!(error instanceof StaleGenerationError));
  assert.equal(error.message, "boom");
});

test("peonErrorFromBody handles string errors and missing fields", () => {
  assert.equal(peonErrorFromBody({ error: "plain" }, "fallback").message, "plain");
  assert.equal(peonErrorFromBody({}, "fallback").message, "fallback");
});

test("peonErrorFromBody treats an unsafe-integer currentGeneration as absent", () => {
  const error = peonErrorFromBody(
    { error: { code: "stale_generation", message: "boom" }, currentGeneration: 99999999999999999999 },
    "fallback",
  );

  assert.ok(error instanceof StaleGenerationError);
  assert.equal((error as StaleGenerationError).currentGeneration, null);
});

test("syncPersistedSelection applies with skipTest; a user-initiated apply does not", async () => {
  const applyRequests: { skipTest?: boolean }[] = [];
  const baseTransport = transportWithVerify(async (request) => verificationResponse(request.generation));
  const transaction = createPeonSelectionTransaction({
    ...baseTransport,
    apply: async (request) => {
      applyRequests.push({ skipTest: request.skipTest });
      return {
        provider: request.selection.provider,
        model: request.selection.model,
        ollamaBaseUrl: null,
        appliedAt: "now",
        connectionRevision: 1,
      };
    },
  });

  await transaction.verify("opencode");
  await transaction.apply({ provider: "opencode", model: "gpt-5" });
  await transaction.syncPersistedSelection({ provider: "opencode", model: "gpt-5" });

  assert.deepEqual(applyRequests, [
    { skipTest: undefined },
    { skipTest: true },
  ]);
});

test("opening Settings during startup waits for the saved Peon selection to apply", async () => {
  const calls: string[] = [];
  let restore: Promise<void> | undefined;
  const selection = { provider: "opencode", model: "gpt-5" };
  const state = { ...selection, ollamaBaseUrl: null, appliedAt: "now", connectionRevision: 1 };
  const transport = {
    ...transportWithVerify(async ({ generation }) => {
      calls.push(`verify ${generation}`);
      return verificationResponse(generation);
    }),
    pendingRestore: () => restore,
    apply: async () => {
      calls.push("apply");
      return state;
    },
    getApplied: async () => {
      calls.push("read");
      return state;
    },
  };
  const transaction = createPeonSelectionTransaction(transport);
  restore = transaction.syncPersistedSelection(selection).then(() => {});
  const read = transaction.getApplied();
  const verify = transaction.verify("opencode");
  await Promise.all([restore, read, verify]);
  assert.deepEqual(calls, ["verify 1", "apply", "read", "verify 2"]);
});

test("Settings can verify a provider after startup verification fails", async () => {
  let restore: Promise<void> | undefined;
  const transaction = createPeonSelectionTransaction({
    ...transportWithVerify(async ({ generation }) => {
      if (generation === 1) throw new Error("provider offline");
      return verificationResponse(generation);
    }),
    pendingRestore: () => restore,
  });
  const startup = transaction.syncPersistedSelection({ provider: "opencode", model: "gpt-5" });
  // The main process reports the failure and lets Settings recover.
  restore = assert.rejects(startup, /provider offline/);
  const result = await transaction.verify("opencode");
  await restore;
  assert.equal(result.generation, 2);
});
