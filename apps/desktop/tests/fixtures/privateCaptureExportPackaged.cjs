// Run with ELECTRON_RUN_AS_NODE=1 using the executable in the macOS app bundle.
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { accessSync, constants, lstatSync, mkdtempSync, readFileSync, readdirSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { dirname, join, resolve } = require("node:path");
const { test } = require("node:test");

assert(process.platform === "darwin" && process.versions.electron, "Run with packaged macOS Electron");
const resources = resolve(dirname(process.execPath), "../Resources");
const binary = join(resources, "orkworksd");
accessSync(binary, constants.X_OK);
const { preparePrivateCaptureExport } = require(join(resources, "app.asar", "dist-electron", "privateCaptureExport.js"));

const filename = "chosen.json";
const packet = '{ "synthetic": "packaged export ☃" }\n';

async function withExport(check) {
  const root = mkdtempSync(join(tmpdir(), "orkworks-packaged-capture-"));
  const target = join(root, filename);
  const control = new AbortController();
  let child;
  let closed;
  try {
    const helper = await preparePrivateCaptureExport(binary, target, control.signal, {
      launch(executable, args, options) {
        child = spawn(executable, args, options);
        const watchdog = setTimeout(() => child.kill("SIGKILL"), 40_000);
        closed = new Promise(resolveClose => {
          child.once("close", (code, signal) => {
            clearTimeout(watchdog);
            resolveClose({ code, signal });
          });
        });
        return child;
      },
    });
    const entries = readdirSync(root);
    assert.equal(entries.length, 1, "Preflight must create exactly one stage");
    const [stageName] = entries;
    assert.notEqual(stageName, filename, "Preflight must leave the destination absent");
    const stage = join(root, stageName);
    const original = assertPrivateFile(stage);
    assert.equal(original.size, 0, "Preflight must leave the stage empty");
    await check({ root, target, helper, child, closed, control, stage, stageName, original });
  } finally {
    control.abort();
    try {
      if (closed) await closed;
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }
}

function assertPrivateFile(path) {
  const stats = lstatSync(path);
  assert(stats.isFile(), "Expected a regular file");
  assert.equal(stats.uid, process.getuid());
  assert.equal(stats.mode & 0o7777, 0o600);
  assert.equal(stats.nlink, 1);
  const aclListing = execFileSync("/bin/ls", ["-lde", path], { encoding: "utf8", timeout: 5000 });
  assert.equal(aclListing.trimEnd().split("\n").length, 1, "Expected no extended ACL entries");
  return stats;
}

function assertExactPacket(path) {
  assert(readFileSync(path).equals(Buffer.from(packet)), "Expected the exact synthetic bytes");
}

test("packaged client publishes the original private stage only on commit", async () => {
  await withExport(async ({ root, target, helper, stageName, original }) => {
    await helper.stage(packet);
    assert.deepEqual(readdirSync(root), [stageName]);
    assert.equal(await helper.commit(), "saved");
    assert.deepEqual(readdirSync(root), [filename]);
    const published = assertPrivateFile(target);
    assert.equal(published.dev, original.dev);
    assert.equal(published.ino, original.ino);
    assertExactPacket(target);
  });
});

test("packaged worker cleans a staged capture on precommit pipe closure", async () => {
  await withExport(async ({ root, helper, closed, control }) => {
    await helper.stage(packet);
    control.abort();
    assert.deepEqual(await closed, { code: 1, signal: null });
    assert.deepEqual(readdirSync(root), []);
  });
});

test("forced worker exit after ready leaves an empty private stage and no destination", async () => {
  await withExport(async ({ root, helper, child, closed, stage, stageName, original }) => {
    await helper.stage(packet);
    // Keep the commit pipe open and kill only the fixture's worker so the
    // ready acknowledgement is observed without running orderly EOF cleanup.
    assert(child.kill("SIGKILL"), "Expected to signal the fixture worker");
    assert.deepEqual(await closed, { code: null, signal: "SIGKILL" });
    assert.deepEqual(readdirSync(root), [stageName]);
    const residue = assertPrivateFile(stage);
    assert.equal(residue.dev, original.dev);
    assert.equal(residue.ino, original.ino);
    assert.equal(residue.size, 0, "Precommit crash residue must contain no packet bytes");
  });
});
