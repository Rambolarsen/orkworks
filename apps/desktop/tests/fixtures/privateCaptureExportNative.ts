// Real Node/libuv stdio ↔ packaged-sidecar-protocol proof. Synthetic files only.
// Run through crates/orkworksd/tests/peon_capture_export_helper.rs.
import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { preparePrivateCaptureExport } from "../../electron/privateCaptureExport.ts";

const binary = process.argv[2]!;
const packet = '{ "synthetic": "actual pipe receipt ☃" }\n';
const root = mkdtempSync(join(tmpdir(), "orkworks-export-helper-proof-"));
chmodSync(root, 0o700);
const target = join(root, "chosen.json");
const unavailable = /Private capture export unavailable/;
async function expectEmpty() {
  const deadline = Date.now() + 5000;
  while (readdirSync(root).length && Date.now() < deadline) await delay(20);
  assert.deepEqual(readdirSync(root), []);
}

try {
  const control = new AbortController();
  const helper = await preparePrivateCaptureExport(binary, target, control.signal);
  const [stage] = readdirSync(root);
  assert(stage && stage !== "chosen.json");
  assert.equal(statSync(join(root, stage)).size, 0);
  assert.equal(statSync(join(root, stage)).mode & 0o777, 0o600);
  await helper.stage(packet);
  assert.deepEqual(readdirSync(root), [stage]);
  const result = helper.commit();
  // Owner already authorized the one-shot copy; later local abort cannot
  // retract the dispatched commit or offer a retry.
  control.abort();
  assert.equal(await result, "saved");
  assert.deepEqual(readdirSync(root), ["chosen.json"]);
  assert.deepEqual(readFileSync(target), Buffer.from(packet));
  assert.equal(statSync(target).mode & 0o777, 0o600);
  await assert.rejects(helper.commit(), unavailable);
  rmSync(target);

  const before = new AbortController();
  const pending = await preparePrivateCaptureExport(binary, target, before.signal);
  before.abort();
  await assert.rejects(pending.stage(packet), unavailable);
  await expectEmpty();

  const after = new AbortController();
  const staged = await preparePrivateCaptureExport(binary, target, after.signal);
  await staged.stage(packet);
  after.abort();
  await assert.rejects(staged.commit(), unavailable);
  await expectEmpty();

  writeFileSync(target, "already present", { mode: 0o600 });
  await assert.rejects(preparePrivateCaptureExport(binary, target, new AbortController().signal), unavailable);
  assert.equal(readFileSync(target, "utf8"), "already present");
  assert.deepEqual(readdirSync(root), ["chosen.json"]);
} finally {
  rmSync(root, { recursive: true, force: true });
}
