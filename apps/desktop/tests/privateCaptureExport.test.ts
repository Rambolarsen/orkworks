import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { preparePrivateCaptureExport } from "../electron/privateCaptureExport.ts";

const fixture = fileURLToPath(new URL("./fixtures/privateCaptureExportWorker.mjs", import.meta.url));
const destination = resolve("/", "synthetic owner capture.json");
const packet = '{ "synthetic": "exact bytes ☃" }\n';
const binaryPath = resolve("unused-native-helper");
const error = /Private capture export unavailable/;

function prepare(scenario: string, signal = new AbortController().signal, deadlineMs = 4000) {
  return preparePrivateCaptureExport(binaryPath, destination, signal, {
    deadlineMs,
    launch(binary, args, options) {
      assert.equal(binary, binaryPath);
      assert.deepEqual(args, ["--peon-capture-export-v1"]);
      assert.deepEqual(options.env, {});
      assert.deepEqual(options.stdio, ["pipe", "pipe", "ignore"]);
      assert.equal(options.shell, false);
      assert.equal(options.windowsHide, true);
      assert.equal(options.cwd, resolve("/"));
      return spawn(process.execPath, [fixture, scenario], options);
    },
  });
}

test("private client sends exact frame bytes and commits once", async () => {
  const helper = await prepare("normal");
  await assert.rejects(helper.commit(), error);
  await helper.stage(packet);
  await assert.rejects(helper.stage(packet), error);
  assert.equal(await helper.commit(), "saved");
  await assert.rejects(helper.commit(), error);
});

test("abort before preflight or while awaiting staged receipt refuses", async () => {
  const aborted = new AbortController();
  aborted.abort();
  await assert.rejects(prepare("normal", aborted.signal), error);
  const silent = new AbortController();
  const pending = prepare("silent", silent.signal);
  silent.abort();
  await assert.rejects(pending, error);

  const staged = new AbortController();
  const helper = await prepare("stage-wait", staged.signal);
  const staging = helper.stage(packet);
  staged.abort();
  await assert.rejects(staging, error);
  await assert.rejects(helper.commit(), error);
});

test("ready cancellation closes input and cannot be committed", async () => {
  const controller = new AbortController();
  const helper = await prepare("normal", controller.signal);
  await helper.stage(packet);
  controller.abort();
  await assert.rejects(helper.commit(), error);
  helper.cancel();
});

test("commit dispatch is irreversible to later local abort", async () => {
  const controller = new AbortController();
  const helper = await prepare("late", controller.signal);
  await helper.stage(packet);
  const result = helper.commit();
  controller.abort();
  helper.cancel();
  await assert.rejects(helper.commit(), error);
  assert.equal(await result, "saved");
});

test("missing, malformed, or nonzero post-commit result is unknown", async () => {
  for (const scenario of ["lost", "trailing", "bad-exit"]) {
    const helper = await prepare(scenario);
    await helper.stage(packet);
    assert.equal(await helper.commit(), "unknown");
    await assert.rejects(helper.commit(), error);
  }
});

test("legacy preflight reply refuses preparation before packet transfer", async () => {
  const controller = new AbortController();
  try {
    await assert.rejects(prepare("legacy", controller.signal), error);
  } finally {
    controller.abort();
  }
});

test("refused, invalid, and silent preflight are content-free failures", async () => {
  for (const scenario of ["refused", "invalid", "silent"]) {
    await assert.rejects(prepare(scenario, new AbortController().signal, 700), failure => {
      assert.match(String(failure), error);
      assert.doesNotMatch(String(failure), /NOT-CONTROL|synthetic owner|exact bytes/);
      return true;
    });
  }
});

test("invalid packet bytes cannot reach the staged/commit phase", async () => {
  for (const bad of ["[]", "", '{ "synthetic": "' + "x".repeat(65536) + '" }', '{"s":"\ud800"}']) {
    const helper = await prepare("normal");
    await assert.rejects(helper.stage(bad), error);
    await assert.rejects(helper.commit(), error);
    helper.cancel();
  }
});

test("post-commit wait deadline reports unknown without retry or retraction", { timeout: 10_000 }, async (t) => {
  // Keep real helper startup and staging outside the simulated deadline.
  const deadlineMs = 700;
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const helper = await prepare("postcommit-silent", t.signal, deadlineMs);
  await helper.stage(packet);
  const result = helper.commit();
  t.mock.timers.tick(deadlineMs - 1);
  assert.equal(await Promise.race([result, "pending"]), "pending");
  t.mock.timers.tick(1);
  assert.equal(await Promise.race([result, "pending"]), "unknown");
  await assert.rejects(helper.commit(), error);
});
