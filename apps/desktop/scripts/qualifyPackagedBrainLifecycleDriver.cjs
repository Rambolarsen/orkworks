const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const fs = require("node:fs");
const { join, toNamespacedPath } = require("node:path");

const [asar, ordinaryBinary, qualificationBinary, root] = process.argv.slice(2);
const { createSidecarLifecycle } = require(join(asar, "dist-electron", "sidecarLifecycle.js"));
const { createWorkspaceSwitchCoordinator } = require(join(asar, "dist-electron", "workspaceSwitchCoordinator.js"));
const START = "/qualification/brain/start";
const STOP = "/qualification/brain/shutdown";
const children = new Set();

async function request(port, route, token, desktop, body, signal = AbortSignal.timeout(12000)) {
  const response = await fetch("http://127.0.0.1:" + port + route, {
    method: "POST",
    headers: {
      [desktop ? "x-orkworks-open-plan-token" : "x-orkworks-renderer-token"]: token,
      "content-type": "application/json",
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  });
  const text = await response.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* errors may have a plain body */ }
  return { status: response.status, json, text };
}

function assertReaped(pid) {
  assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
}

function makeSidecar(binary, graceful) {
  const rendererToken = randomBytes(32).toString("hex");
  let desktopToken;
  let port;
  let spawnCount = 0;
  const shutdowns = [];
  const lifecycle = createSidecarLifecycle({
    spawn(cwd) {
      ++spawnCount;
      desktopToken = randomBytes(32).toString("hex");
      const env = { ...process.env, ORKWORKS_OPEN_PLAN_TOKEN: desktopToken, ORKWORKS_RENDERER_TOKEN: rendererToken };
      delete env.ELECTRON_RUN_AS_NODE;
      // Match the normal desktop main sidecar launch options.
      const child = spawn(binary, [], { cwd, stdio: ["ignore", "pipe", "pipe"], env });
      children.add(child);
      child.on("exit", () => children.delete(child));
      child.stderr.on("data", (output) => process.stderr.write(output));
      return child;
    },
    requestShutdown: graceful ? async (exactPort, signal) => {
      const reply = await request(exactPort, STOP, desktopToken, true, undefined, signal);
      shutdowns.push(reply);
      assert.equal(reply.status, 200);
      assert.deepEqual(reply.json, { settled: true });
    } : undefined,
    callbacks: {
      onReady(readyPort) { port = readyPort; },
      onUnavailable() {},
      onState() {},
    },
    now: () => performance.now(),
    setTimeout,
    clearTimeout,
    cleanupTimeoutMs: 4000,
  });
  return {
    lifecycle,
    shutdowns,
    spawnCount: () => spawnCount,
    adopt(workspace) {
      return request(port, "/workspace", rendererToken, false, {
        path: workspace,
        workspaceIdentity: toNamespacedPath(workspace),
      });
    },
    desktop(route) { return request(port, route, desktopToken, true); },
    renderer(route) { return request(port, route, rendererToken, false); },
  };
}

function coordinator(sidecar, current) {
  return createWorkspaceSwitchCoordinator({
    initialWorkspacePath: current,
    validateDestination: (path) => path,
    setWorkspacePath() {},
    closeCurrentRuntime: () => sidecar.lifecycle.stop(),
    async startRuntime(path) {
      const port = await sidecar.lifecycle.start(path);
      const adopted = await sidecar.adopt(path);
      assert.equal(adopted.status, 200, adopted.text);
      return { port, workspace: adopted.json };
    },
    cleanupAttemptedRuntime: () => sidecar.lifecycle.stop(),
    rememberWorkspace: () => null,
    publish() {},
  });
}

async function main() {
  assert.ok(process.versions.electron, "requires the actual packaged Electron runtime");
  const first = join(root, "workspace-a");
  const second = join(root, "workspace-b");
  fs.mkdirSync(first);
  fs.mkdirSync(second);
  const a = fs.realpathSync.native(first);
  const b = fs.realpathSync.native(second);

  const ordinary = makeSidecar(ordinaryBinary, false);
  await ordinary.lifecycle.start(a);
  assert.equal((await ordinary.desktop(START)).status, 404, "ordinary artifact must exclude fixture routes");
  assert.equal((await ordinary.desktop(STOP)).status, 404, "ordinary artifact must exclude the qualification stop route");
  await ordinary.lifecycle.stop();

  const happy = makeSidecar(qualificationBinary, true);
  await happy.lifecycle.start(a);
  assert.equal((await happy.adopt(a)).status, 200);
  assert.equal((await happy.renderer(START)).status, 403);
  const admitted = await happy.desktop(START);
  assert.equal(admitted.status, 200, admitted.text);
  assert.ok(Number.isInteger(admitted.json.jobMembers) && admitted.json.jobMembers >= 1);
  assert.ok(admitted.json.pid > 0);
  assert.doesNotThrow(() => process.kill(admitted.json.pid, 0));
  const report = fs.readFileSync(admitted.json.reportPath);
  assert.equal((await happy.adopt(a)).status, 409);
  assert.deepEqual(fs.readFileSync(admitted.json.reportPath), report);
  assert.equal((await happy.renderer(STOP)).status, 403);
  const happyCoordinator = coordinator(happy, a);
  assert.equal((await happyCoordinator.quit()).ok, true);
  assert.equal(happy.shutdowns.length, 1);
  assertReaped(admitted.json.pid);
  await happy.lifecycle.start(a);
  assert.equal((await happy.adopt(a)).status, 200);
  assert.deepEqual(fs.readFileSync(admitted.json.reportPath), report);
  await happy.lifecycle.stop();

  const stalled = makeSidecar(qualificationBinary, true);
  await stalled.lifecycle.start(a);
  assert.equal((await stalled.adopt(a)).status, 200);
  const held = await stalled.desktop(START + "?holdJobQuery=true");
  assert.equal(held.status, 200, held.text);
  assert.ok(Number.isInteger(held.json.jobMembers) && held.json.jobMembers >= 1);
  const retiredReport = fs.readFileSync(held.json.reportPath);
  const unrelated = await stalled.adopt(b);
  assert.equal(unrelated.status, 200, unrelated.text);
  assertReaped(held.json.pid);
  assert.equal((await stalled.adopt(a)).status, 409);
  assert.deepEqual(fs.readFileSync(held.json.reportPath), retiredReport);
  const refused = await coordinator(stalled, b).switchWorkspace(a);
  assert.equal(refused.ok, false);
  assert.equal(refused.state, "unresolved");
  assert.equal(stalled.spawnCount(), 1);
  assert.equal(stalled.shutdowns[0].status, 409);
  assert.deepEqual(stalled.shutdowns[0].json, { settled: false, reason: "cleanup_timeout" });
  assert.equal((await stalled.adopt(b)).status, 409, "shutdown closes adoption admission");
  assert.equal((await stalled.desktop(START)).status, 409, "shutdown closes run admission");

  return {
    status: "passed",
    electron: process.versions.electron,
    platform: process.platform,
    arch: process.arch,
    activeJobMembersAtReadiness: {
      graceful: admitted.json.jobMembers,
      retired: held.json.jobMembers,
    },
    scenarios: {
      ordinaryBuildExcludesQualification: true,
      desktopOnlyAuthorization: true,
      matchingAdoptionDefersBeforeReportWrite: true,
      gracefulStopSettlesAndReopens: true,
      retiredOwnerTimeoutRefusesReplacement: true,
      timeoutClosesAdmission: true,
    },
  };
}

async function closeChildren() {
  await Promise.all([...children].map((child) => new Promise((resolve) => {
    child.once("exit", resolve);
    if (child.exitCode !== null || child.signalCode !== null) resolve();
    else child.kill();
  })));
}

main()
  .then(async (receipt) => {
    await closeChildren();
    console.log(JSON.stringify(receipt));
  })
  .catch(async (error) => {
    console.error(error);
    await closeChildren();
    process.exitCode = 1;
  });
