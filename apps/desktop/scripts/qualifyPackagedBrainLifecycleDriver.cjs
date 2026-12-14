const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const fs = require("node:fs");
const { join, toNamespacedPath } = require("node:path");
const { app } = require("electron");

const [asar, ordinaryBinary, qualificationBinary, root, receiptPath, profileRoot] =
  JSON.parse(process.env.ORKWORKS_BRAIN_LIFECYCLE_ARGS);
const userData = join(root, "electron-profile");
fs.mkdirSync(userData);
app.setPath("userData", userData);
const { createSidecarLifecycle } = require(join(asar, "dist-electron", "sidecarLifecycle.js"));
const { createWorkspaceRuntime, registerWorkspaceQuit } = require(join(asar, "dist-electron", "workspaceRuntime.js"));
const { sidecarSend } = require(join(asar, "dist-electron", "sidecarClient.js"));
const { createUpdateService } = require(join(asar, "dist-electron", "updateService.js"));
const { DEFAULT_SETTINGS } = require(join(asar, "dist-electron", "settingsMemory.js"));
const START = "/qualification/brain/start";
const STOP = "/lifecycle/shutdown";
const BRAIN = "/taskmaster/brain-analysis";
const REGISTERED = "--windows-brain-registered-qualification";
const DIRECT = "--windows-brain-direct-path-qualification";
const WRAPPER = "--windows-brain-wrapper-qualification";
const WRAPPER_WORKER = "--windows-brain-wrapper-worker";
const children = new Set();

async function request(port, route, token, desktop, body, signal = AbortSignal.timeout(12000), method = "POST") {
  const response = await fetch("http://127.0.0.1:" + port + route, {
    method,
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

function makeSidecar(binary, graceful, args = []) {
  const rendererToken = randomBytes(32).toString("hex");
  let desktopToken;
  let port;
  let spawnCount = 0;
  let child;
  let shutdownGate;
  const shutdowns = [];
  function launch(cwd, token) {
    ++spawnCount;
    desktopToken = token;
    const env = { ...process.env, ORKWORKS_OPEN_PLAN_TOKEN: desktopToken, ORKWORKS_RENDERER_TOKEN: rendererToken };
    delete env.ELECTRON_RUN_AS_NODE;
    if (args[0] === DIRECT || args[0] === WRAPPER) {
      for (const key of Object.keys(env)) {
        if (["PATH", "PATHEXT"].includes(key.toUpperCase())) delete env[key];
      }
      env.Path = args[0] === WRAPPER ? [join(args[1], "shadow"), args[1]].join(";") : args[1];
      env.PATHEXT = args[0] === WRAPPER ? ".CMD;.BAT" : ".EXE";
    }
    if (args.includes(REGISTERED) || args[0] === DIRECT || args[0] === WRAPPER) {
      env.REGISTERED_BRAIN_QUALIFICATION_SENTINEL = "retained";
      env.ORKWORKS_REGISTERED_BRAIN_SCRUB_SENTINEL = "removed";
      env.BASH_ENV = "must-not-reach-the-fixture";
    }
    child = spawn(binary, args, { cwd, stdio: ["ignore", "pipe", "pipe"], env });
    const owned = child;
    children.add(owned);
    owned.on("exit", () => children.delete(owned));
    owned.stderr.on("data", (output) => process.stderr.write(output));
    return owned;
  }
  const lifecycle = createSidecarLifecycle({
    spawn: (cwd) => launch(cwd, randomBytes(32).toString("hex")),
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
  let settings = structuredClone(DEFAULT_SETTINGS);
  const runtimeFetch = async (url, init) => {
    const headers = new Headers(init?.headers);
    headers.set("x-orkworks-renderer-token", rendererToken);
    const response = await fetch(url, { ...init, headers });
    if (url.endsWith(STOP)) {
      shutdowns.push({ status: response.status, json: await response.clone().json() });
      if (shutdownGate) {
        shutdownGate.received.resolve();
        await shutdownGate.proceed.promise;
      }
    }
    return response;
  };
  const runtime = createWorkspaceRuntime({
    spawnSidecar: launch,
    sidecarSend: (exactPort, endpoint, init) =>
      sidecarSend(exactPort, endpoint, { ...init, fetchImpl: runtimeFetch }),
    fetch: runtimeFetch,
    validateDestination: (path) => path,
    canonicalizePath: (path) => fs.realpathSync.native(path),
    rememberWorkspacePath: () => ({ diagnostic: null }),
    forgetWorkspacePath: async () => ({ historyDiagnostic: null }),
    getSettings: () => settings,
    writeSettings: (next) => { settings = next; },
    enqueueSettingsWrite: async (operation) => operation(),
    clearProviderModelsCache() {},
    initialHistoryDiagnostic: null,
    timers: { now: () => performance.now(), setTimeout, clearTimeout, cleanupTimeoutMs: 4000 },
    logger: { log() {}, warn: console.error, error: console.error },
  });
  return {
    lifecycle,
    runtime,
    async open(path) {
      const result = await runtime.openWorkspace(path);
      assert.equal(result.ok, true, JSON.stringify(result));
      port = await runtime.getReadiness();
    },
    shutdowns,
    holdShutdownReceipt() {
      const received = Promise.withResolvers();
      const proceed = Promise.withResolvers();
      shutdownGate = { received, proceed };
      return { received: received.promise, release: proceed.resolve };
    },
    async waitForCleanExit() {
      const owned = child;
      if (owned.exitCode === null && owned.signalCode === null) {
        await new Promise((resolve) => owned.once("exit", resolve));
      }
      assert.equal(owned.exitCode, 0);
    },
    forceExit() {
      return new Promise((resolve, reject) => {
        child.once("exit", resolve);
        if (!child.kill()) reject(new Error("could not force the owned sidecar to exit"));
      });
    },
    spawnCount: () => spawnCount,
    adopt(workspace) {
      return request(port, "/workspace", rendererToken, false, {
        path: workspace,
        workspaceIdentity: toNamespacedPath(workspace),
      });
    },
    desktop(route, body, method) {
      return request(port, route, desktopToken, true, body, undefined, method);
    },
    renderer(route) { return request(port, route, rendererToken, false); },
  };
}

async function main() {
  assert.ok(process.versions.electron, "requires the actual packaged Electron runtime");
  const first = join(root, "workspace-a");
  const second = join(root, "workspace-b");
  const forceRoot = join(root, "workspace-forced");
  fs.mkdirSync(first);
  fs.mkdirSync(second);
  fs.mkdirSync(forceRoot);
  const a = fs.realpathSync.native(first);
  const b = fs.realpathSync.native(second);
  const f = fs.realpathSync.native(forceRoot);

  // The ordinary binary must start its regular listener even with the
  // fixture-only supervisor switch. A leaked supervisor would exit on EOF.
  const ordinary = makeSidecar(ordinaryBinary, false, ["--windows-brain-qualification-supervisor"]);
  await ordinary.lifecycle.start(a);
  assert.equal((await ordinary.desktop(START)).status, 404, "ordinary artifact must exclude fixture routes");
  assert.equal((await ordinary.desktop(STOP)).status, 404, "ordinary artifact must exclude the qualification stop route");
  await ordinary.lifecycle.stop();
  const ordinaryDescendant = makeSidecar(ordinaryBinary, false, ["--windows-brain-qualification-descendant"]);
  await ordinaryDescendant.lifecycle.start(a);
  await ordinaryDescendant.lifecycle.stop();
  const ordinaryWrapper = makeSidecar(ordinaryBinary, false, [WRAPPER_WORKER, "codex"]);
  await ordinaryWrapper.lifecycle.start(a);
  await ordinaryWrapper.lifecycle.stop();
  assert.equal(fs.existsSync(join(a, ".brain-launch-qualification-descendant.json")), false);


  const happy = makeSidecar(qualificationBinary, true);
  await happy.open(a);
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
  assert.equal((await happy.runtime.quit()).ok, true);
  assert.equal(happy.shutdowns.length, 1);
  assertReaped(admitted.json.pid);
  await happy.open(a);
  assert.deepEqual(fs.readFileSync(admitted.json.reportPath), report);
  const updateRun = await happy.desktop(START);
  assert.equal(updateRun.status, 200, updateRun.text);
  await installSyntheticUpdate(happy, updateRun.json.pid);

  const stalled = makeSidecar(qualificationBinary, true);
  await stalled.open(a);
  const held = await stalled.desktop(START + "?holdJobQuery=true");
  assert.equal(held.status, 200, held.text);
  assert.ok(Number.isInteger(held.json.jobMembers) && held.json.jobMembers >= 1);
  const retiredReport = fs.readFileSync(held.json.reportPath);
  const unrelated = await stalled.adopt(b);
  assert.equal(unrelated.status, 200, unrelated.text);
  assertReaped(held.json.pid);
  assert.equal((await stalled.adopt(a)).status, 409);
  assert.deepEqual(fs.readFileSync(held.json.reportPath), retiredReport);
  const refused = await stalled.runtime.openWorkspace(b);
  assert.equal(refused.ok, false);
  assert.equal(refused.state, "unresolved");
  assert.equal(stalled.spawnCount(), 1);
  assert.equal(stalled.shutdowns[0].status, 409);
  assert.deepEqual(stalled.shutdowns[0].json, { settled: false, reason: "cleanup_timeout" });
  assert.equal((await stalled.adopt(b)).status, 409, "shutdown closes adoption admission");
  assert.equal((await stalled.desktop(START)).status, 409, "shutdown closes run admission");

  const forced = makeSidecar(qualificationBinary, true);
  const unrelatedSidecar = makeSidecar(qualificationBinary, true);
  await unrelatedSidecar.lifecycle.start(b);
  await forced.lifecycle.start(f);
  assert.equal((await forced.adopt(f)).status, 200);
  const supervised = await forced.desktop(START + "?superviseForcedStop=true");
  assert.equal(supervised.status, 200, supervised.text);
  assert.ok(supervised.json.recoveryReceiptPath);
  const beforeForce = fs.readFileSync(supervised.json.reportPath);
  const replacement = makeSidecar(qualificationBinary, true);
  await replacement.lifecycle.start(f);
  assert.equal((await replacement.adopt(f)).status, 409, "original sidecar still holds the lease");
  await replacement.lifecycle.stop();

  await forced.forceExit();
  await assert.rejects(forced.lifecycle.retry(), /unresolved/i);
  assert.equal(forced.spawnCount(), 1);
  assert.equal((await unrelatedSidecar.renderer(START)).status, 403);
  await unrelatedSidecar.lifecycle.stop();

  await recoverForcedWorkspace(replacement, f, supervised.json.recoveryReceiptPath);
  assert.deepEqual(fs.readFileSync(supervised.json.reportPath), beforeForce);
  await replacement.lifecycle.stop();

  const bare = makeSidecar(qualificationBinary, true);
  await bare.lifecycle.start(f);
  assert.equal((await bare.adopt(f)).status, 200);
  const withoutCustody = await bare.desktop(START);
  assert.equal(withoutCustody.status, 200, withoutCustody.text);
  assert.equal(withoutCustody.json.recoveryReceiptPath, null);
  await bare.forceExit();
  const withheld = makeSidecar(qualificationBinary, true);
  await assert.rejects(recoverForcedWorkspace(withheld, f, withoutCustody.json.recoveryReceiptPath),
    /supervisor custody is missing/);
  assert.equal(withheld.spawnCount(), 0);

  await closeChildren();
  await exerciseRegisteredBrain();
  await exerciseStaleRegisteredBrain();
  // All registered runs have settled and their sidecars have exited. Preserve
  // the disposable counter separately so the four inherited runs can each
  // exercise ordinary admission under the real daily limit.
  assert.equal(children.size, 0);
  const usagePath = join(profileRoot, "taskmaster", "brain-analysis-usage.json");
  const registeredUsage = JSON.parse(fs.readFileSync(usagePath, "utf8"));
  assert.equal(registeredUsage.count, 1);
  fs.renameSync(usagePath, join(root, "registered-brain-analysis-usage.json"));
  await exerciseInheritedBrain(DIRECT);
  await exerciseInheritedBrain(WRAPPER);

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
      updateWaitsForSettlement: true,
      retiredOwnerTimeoutRefusesReplacement: true,
      timeoutClosesAdmission: true,
      forcedRecoveryRequiresNativeCustodyAndWorkspaceLease: true,
      missingNativeCustodyRefusesRecovery: true,
      registeredInvocationSettlesPipesAndDescendants: true,
      registeredCancellationRetainsNativeCustody: true,
      registeredQueryFailureBlocksAdoptionAndShutdown: true,
      registeredSharedOwnerManualAndBackgroundSettle: true,
      registeredSharedOwnerStaleSelectionNeverResumes: true,
      inheritedCodexDirectManualAndBackgroundSettle: true,
      claudeDirectManualAndBackgroundSettle: true,
      inheritedCodexCmdManualAndBackgroundSettle: true,
      claudeBatManualAndBackgroundSettle: true,
      changedAndShadowedWrappersRefuseLaunch: true,
    },
  };
}

async function configureBrain(sidecar, provider = "codex", model = "gpt-5.4", background = false) {
  const settingsRoute = "/settings/taskmaster";
  const current = await sidecar.desktop(settingsRoute, undefined, "GET");
  assert.equal(current.status, 200, current.text);
  const settings = await sidecar.desktop(settingsRoute, {
    ...current.json.settings,
    selection: { provider, model },
    backgroundBrainAnalysis: background,
  });
  assert.equal(settings.status, 200, settings.text);
  const starter = JSON.parse(fs.readFileSync(join(process.resourcesPath, "knowledge", "starter.json"), "utf8"));
  const knowledge = await sidecar.desktop(settingsRoute + "/knowledge", starter);
  assert.equal(knowledge.status, 200, knowledge.text);
}

async function approveBrain(sidecar, background = false) {
  const review = await sidecar.desktop("/settings/privacy/taskmaster-disclosure/review", {
    purpose: background ? "taskmaster_background" : "taskmaster_manual",
  });
  assert.equal(review.status, 200, review.text);
  const approved = await sidecar.desktop("/settings/privacy/authority", {
    action: background ? "approveTaskmasterBackground" : "approveTaskmasterManual",
    expectedRevision: review.json.expectedRevision,
    reviewToken: review.json.reviewToken,
  });
  assert.equal(approved.status, 200, approved.text);
}

async function exerciseRegisteredBrain() {
  for (const [mode, background] of [
    ["descendant", false], ["descendant", true], ["cancel", false], ["query", false],
  ]) {
    const requested = join(root, "Registered Brain qualification " + mode + (background ? " background" : "") + " ø");
    fs.mkdirSync(requested);
    const workspace = fs.realpathSync.native(requested);
    fs.writeFileSync(join(workspace, "AGENTS.md"), "# Disposable qualification workspace\n");
    fs.writeFileSync(join(workspace, ".brain-launch-qualification-mode"), mode);
    const sidecar = makeSidecar(qualificationBinary, true, [REGISTERED]);
    await sidecar.lifecycle.start(workspace);
    assert.equal((await sidecar.adopt(workspace)).status, 200);
    await configureBrain(sidecar, "codex", "gpt-5.4", background);
    if (mode === "descendant") {
      fs.writeFileSync(join(workspace, ".brain-launch-qualification-hold-leader"), "");
    }

    const denied = await sidecar.desktop(BRAIN);
    assert.equal(denied.status, 200, denied.text);
    assert.notEqual(denied.json.outcome, "started");
    assert.equal(fs.existsSync(join(workspace, ".brain-launch-qualification-started.json")), false);
    const prior = await sidecar.desktop(BRAIN, undefined, "GET");
    assert.equal(prior.status, 200, prior.text);
    assert.equal(prior.json.run, undefined);

    await approveBrain(sidecar, background);
    let runId;
    if (background) {
      const adopted = await sidecar.adopt(workspace);
      assert.ok([200, 409].includes(adopted.status), adopted.text);
    } else {
      const started = await sidecar.desktop(BRAIN);
      assert.equal(started.status, 200, started.text);
      assert.equal(started.json.outcome, "started", started.text);
      runId = started.json.runId;
    }
    const child = await readRecoveryReceipt(join(workspace, ".brain-launch-qualification-started.json"));
    assert.ok(child.pid > 0);
    if (mode === "descendant") {
      const running = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(running.status, 200, running.text);
      assert.equal(running.json.run?.state, "running");
      assert.equal(running.json.run?.provider, "codex");
      assert.equal(running.json.run?.isManual, !background);
      if (runId !== undefined) assert.equal(running.json.run.id, runId);
      runId = running.json.run.id;
      assert.equal(running.json.latestSnapshot, undefined);
      assert.equal((await sidecar.adopt(workspace)).status, 409);
      fs.writeFileSync(join(workspace, ".brain-launch-qualification-release"), "");
    }
    if (mode === "cancel") {
      const cancelled = await sidecar.desktop(BRAIN + "/cancel");
      assert.equal(cancelled.status, 200, cancelled.text);
      assert.equal(cancelled.json.cancelled, true);
    }
    if (mode !== "descendant") {
      await readRecoveryReceipt(join(workspace, ".brain-launch-qualification-query.json"));
      assert.equal((await sidecar.adopt(workspace)).status, 409);
      if (mode === "query") {
        const stopped = await sidecar.desktop(STOP);
        assert.equal(stopped.status, 409, stopped.text);
        assert.equal(stopped.json.reason, "cleanup_timeout");
      }
      fs.writeFileSync(join(workspace, ".brain-launch-qualification-release"), "");
    }
    const evidence = await readRecoveryReceipt(join(workspace, ".brain-launch-qualification-settled.json"));
    if (mode === "cancel") assert.notEqual(evidence.exitCode, 0);
    else assert.equal(evidence.exitCode, 0);
    assert.equal(evidence.activeJobMembers, 0);
    assert.equal(evidence.pipesSettled, true);
    assert.equal(evidence.helperSettled, true);
    assert.equal(evidence.nativeResumeAttempted, true);
    assert.equal(evidence.outcome, { descendant: "completed", cancel: "cancelled", query: "job_query_failed" }[mode]);
    if (mode === "descendant") {
      const descendant = await readRecoveryReceipt(join(workspace, ".brain-launch-qualification-descendant.json"));
      assert.equal(evidence.descendantObserved, true);
      assertReaped(descendant.pid);
      const deadline = performance.now() + 8000;
      for (;;) {
        const status = await sidecar.desktop(BRAIN, undefined, "GET");
        assert.equal(status.status, 200, status.text);
        // A published snapshot can be observable before the publishing
        // guard leaves the registry. Require both parts of the handoff.
        if (status.json.latestSnapshot && status.json.run?.state === "succeeded") {
          assert.equal(status.json.run.id, runId);
          break;
        }
        assert.ok(performance.now() < deadline, status.text);
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
    }
    assertReaped(child.pid);
    if (mode !== "descendant") {
      const status = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(status.status, 200, status.text);
      assert.equal(status.json.latestSnapshot, undefined);
    }
    await sidecar.lifecycle.stop();
  }
}

async function exerciseStaleRegisteredBrain() {
  const workspace = inheritedWorkspace("Stale registered Brain selection");
  const marker = (suffix) => join(workspace, ".brain-launch-qualification-" + suffix);
  const sidecar = makeSidecar(qualificationBinary, true, [REGISTERED]);
  await sidecar.lifecycle.start(workspace);
  assert.equal((await sidecar.adopt(workspace)).status, 200);
  await configureBrain(sidecar);
  await approveBrain(sidecar);
  fs.writeFileSync(marker("selection-gate"), "");
  const admitted = await sidecar.desktop(BRAIN);
  assert.equal(admitted.status, 200, admitted.text);
  assert.equal(admitted.json.outcome, "started", admitted.text);
  assert.deepEqual(await readRecoveryReceipt(marker("suspended.json")), {
    awaitingSelectionCheck: true,
  });
  fs.writeFileSync(marker("selection-stale"), "");
  fs.writeFileSync(marker("release-selection-check"), "");
  const settled = await readRecoveryReceipt(marker("settled.json"));
  assert.equal(settled.activeJobMembers, 0);
  assert.equal(settled.pipesSettled, true);
  assert.equal(settled.helperSettled, true);
  assert.equal(settled.nativeResumeAttempted, false);
  assert.equal(settled.outcome, "unexpected_failure");
  const deadline = performance.now() + 8000;
  for (;;) {
    const status = await sidecar.desktop(BRAIN, undefined, "GET");
    assert.equal(status.status, 200, status.text);
    assert.equal(status.json.run?.id, admitted.json.runId);
    assert.equal(status.json.latestSnapshot, undefined);
    if (status.json.run.state === "failed") {
      assert.match(status.json.run.error, /selection changed before resume/);
      break;
    }
    assert.ok(performance.now() < deadline, status.text);
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(fs.existsSync(marker("started.json")), false);
  assert.equal(fs.existsSync(marker("descendant.json")), false);
  await sidecar.lifecycle.stop();
}

function inheritedWorkspace(label) {
  const requested = join(root, label + " ø");
  fs.mkdirSync(requested);
  const workspace = fs.realpathSync.native(requested);
  fs.writeFileSync(join(workspace, "AGENTS.md"), "# Disposable inherited Brain workspace\n");
  fs.writeFileSync(join(workspace, ".brain-launch-qualification-mode"), "descendant");
  return workspace;
}

async function exerciseInheritedBrain(selection) {
  const wrapper = selection === WRAPPER;
  const label = wrapper ? "Wrapper" : "Direct";
  const directory = join(root, label + " inherited fixtures ø");
  fs.mkdirSync(directory);
  const fixturePath = fs.realpathSync.native(directory);
  if (wrapper) {
    fs.mkdirSync(join(fixturePath, "shadow"));
    fs.copyFileSync(qualificationBinary, join(fixturePath, "brain-wrapper-worker.exe"), fs.constants.COPYFILE_EXCL);
    for (const [script, profile] of [["codex.cmd", "codex"], ["claude.bat", "claude"]]) {
      fs.writeFileSync(join(fixturePath, script),
        "@echo off\r\n.\\brain-wrapper-worker.exe --windows-brain-wrapper-worker " + profile + "\r\n");
    }
    await exerciseWrapperRefusals(fixturePath);
  } else {
    for (const name of ["codex.exe", "claude.exe"]) {
      fs.copyFileSync(qualificationBinary, join(fixturePath, name), fs.constants.COPYFILE_EXCL);
    }
  }
  for (const [provider, model, script] of [
    ["codex", "gpt-5.4", "codex.cmd"],
    ["claude-code", "claude-sonnet-4-6", "claude.bat"],
  ]) {
    for (const background of [false, true]) {
      const workspace = inheritedWorkspace(label + " " + provider + (background ? " background" : " manual"));
      const marker = (suffix) => join(workspace, ".brain-launch-qualification-" + suffix);

      const sidecar = makeSidecar(qualificationBinary, true, [selection, fixturePath]);
      await sidecar.lifecycle.start(workspace);
      assert.equal((await sidecar.adopt(workspace)).status, 200);
      await configureBrain(sidecar, provider, model, background);
      const prior = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(prior.status, 200, prior.text);
      assert.equal(prior.json.run, undefined);
      await approveBrain(sidecar, background);
      let admittedId;
      if (background) {
        // Ordinary workspace adoption schedules the opted-in background turn.
        // A periodic turn can win the same admission first.
        const adopted = await sidecar.adopt(workspace);
        assert.ok([200, 409].includes(adopted.status), adopted.text);
      } else {
        const admitted = await sidecar.desktop(BRAIN);
        assert.equal(admitted.status, 200, admitted.text);
        assert.equal(admitted.json.outcome, "started", admitted.text);
        admittedId = admitted.json.runId;
      }
      const child = await readRecoveryReceipt(marker("started.json"));
      const descendant = await readRecoveryReceipt(marker("descendant.json"));
      let interpreter;
      if (wrapper) {
        interpreter = await readRecoveryReceipt(marker("interpreter.json"));
        assert.ok(interpreter.pid > 0);
        assert.notEqual(interpreter.pid, child.pid);
        assert.doesNotThrow(() => process.kill(interpreter.pid, 0));
        assert.throws(() => fs.closeSync(fs.openSync(join(fixturePath, script), "r+")), {
          code: /^(EBUSY|EACCES|EPERM)$/,
        });
      }
      const running = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(running.status, 200, running.text);
      assert.equal(running.json.run?.provider, provider);
      assert.equal(running.json.run?.isManual, !background);
      assert.equal(running.json.run?.state, "running");
      assert.equal(running.json.latestSnapshot, undefined);
      const runId = running.json.run.id;
      if (admittedId !== undefined) assert.equal(runId, admittedId);
      assert.equal((await sidecar.adopt(workspace)).status, 409);
      assert.equal(fs.existsSync(marker("settled.json")), false);
      fs.writeFileSync(marker("release"), "");
      const postLeader = await readRecoveryReceipt(marker("post-leader.json"));
      assert.ok(postLeader.activeJobMembers > 0);
      if (interpreter) assertReaped(interpreter.pid);
      assertReaped(child.pid);
      assert.doesNotThrow(() => process.kill(descendant.pid, 0));
      assert.equal((await sidecar.adopt(workspace)).status, 409);
      const draining = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(draining.status, 200, draining.text);
      assert.equal(draining.json.run?.id, runId);
      assert.equal(draining.json.run?.state, "running");
      assert.equal(draining.json.latestSnapshot, undefined);
      assert.equal(fs.existsSync(marker("settled.json")), false);
      fs.writeFileSync(marker("release-descendant"), "");
      const evidence = await readRecoveryReceipt(marker("settled.json"));
      assert.deepEqual(evidence, {
        exitCode: 0, activeJobMembers: 0, pipesSettled: true, helperSettled: true,
        descendantObserved: true, nativeResumeAttempted: true, outcome: "completed",
      });
      assertReaped(child.pid);
      assertReaped(descendant.pid);
      const deadline = performance.now() + 8000;
      for (;;) {
        const status = await sidecar.desktop(BRAIN, undefined, "GET");
        assert.equal(status.status, 200, status.text);
        if (status.json.latestSnapshot && status.json.run?.state === "succeeded") {
          assert.equal(status.json.run.id, runId);
          break;
        }
        assert.ok(performance.now() < deadline, status.text);
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      if (wrapper) {
        const reopenDeadline = performance.now() + 8000;
        for (;;) {
          const adopted = await sidecar.adopt(workspace);
          if (adopted.status === 200) break;
          assert.equal(adopted.status, 409, adopted.text);
          assert.ok(performance.now() < reopenDeadline, adopted.text);
          await new Promise((resolve) => setTimeout(resolve, 25));
        }
      }
      await sidecar.lifecycle.stop();
    }
  }
}

async function exerciseWrapperRefusals(fixturePath) {
  for (const [provider, model, filename, shadowed] of [
    ["codex", "gpt-5.4", "codex.cmd", false],
    ["claude-code", "claude-sonnet-4-6", "claude.bat", true],
  ]) {
    const workspace = inheritedWorkspace("Refused wrapper " + provider);
    const sidecar = makeSidecar(qualificationBinary, true, [WRAPPER, fixturePath]);
    await sidecar.lifecycle.start(workspace);
    assert.equal((await sidecar.adopt(workspace)).status, 200);
    await configureBrain(sidecar, provider, model);
    await approveBrain(sidecar);
    const original = join(fixturePath, filename);
    const originalBytes = fs.readFileSync(original);
    const marker = (suffix) => join(workspace, ".brain-launch-qualification-" + suffix);
    if (shadowed) {
      fs.writeFileSync(marker("selection-gate"), "");
      const admitted = await sidecar.desktop(BRAIN);
      assert.equal(admitted.status, 200, admitted.text);
      assert.equal(admitted.json.outcome, "started", admitted.text);
      assert.deepEqual(await readRecoveryReceipt(marker("suspended.json")), {
        awaitingSelectionCheck: true,
      });
      const shadow = join(fixturePath, "shadow", filename);
      fs.writeFileSync(shadow, "@echo off\r\nexit /b 97\r\n");
      fs.writeFileSync(marker("release-selection-check"), "");
      const settled = await readRecoveryReceipt(marker("settled.json"));
      assert.equal(settled.activeJobMembers, 0);
      assert.equal(settled.pipesSettled, true);
      assert.equal(settled.helperSettled, true);
      assert.equal(settled.nativeResumeAttempted, false);
      assert.equal(settled.outcome, "unexpected_failure");
      const deadline = performance.now() + 8000;
      for (;;) {
        const status = await sidecar.desktop(BRAIN, undefined, "GET");
        assert.equal(status.status, 200, status.text);
        assert.equal(status.json.run?.id, admitted.json.runId);
        assert.equal(status.json.latestSnapshot, undefined);
        if (status.json.run.state === "failed") {
          assert.match(status.json.run.error, /selection changed before resume/);
          break;
        }
        assert.ok(performance.now() < deadline, status.text);
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      fs.rmSync(shadow);
    } else {
      const changedBytes = originalBytes.toString("ascii").replace("@echo off", "@echo OFF");
      assert.equal(Buffer.byteLength(changedBytes), originalBytes.length);
      fs.writeFileSync(original, changedBytes);
      const refused = await sidecar.desktop(BRAIN);
      assert.equal(refused.status, 200, refused.text);
      assert.equal(refused.json.outcome, "unavailable", refused.text);
      assert.equal(refused.json.reason, "batch fixture script contents changed", refused.text);
      const status = await sidecar.desktop(BRAIN, undefined, "GET");
      assert.equal(status.status, 200, status.text);
      assert.equal(status.json.run, undefined);
      assert.equal(status.json.latestSnapshot, undefined);
      assert.equal(fs.existsSync(marker("settled.json")), false);
      fs.writeFileSync(original, originalBytes);
    }
    for (const suffix of ["interpreter", "started", "descendant"]) {
      assert.equal(fs.existsSync(marker(suffix + ".json")), false);
    }
    await sidecar.lifecycle.stop();
  }
}

async function installSyntheticUpdate(sidecar, workerPid) {
  const { runtime } = sidecar;
  const gate = sidecar.holdShutdownReceipt();
  const candidate = {
    identity: {
      channel: "latest", version: "1.0.1", tag: "v1.0.1",
      metadataUrl: "https://example.invalid/latest.yml",
      metadataDigest: "fixture-metadata", payloadDigest: "fixture-payload",
    },
    releaseNotes: null,
    publishedAt: null,
  };
  let emit;
  let installed = false;
  const engine = {
    installationUnavailableReason: null,
    onEvent(listener) { emit = listener; return () => {}; },
    async checkForUpdates(operationId) { emit({ type: "update-available", operationId, candidate }); },
    async downloadUpdate(operationId) { emit({ type: "update-downloaded", operationId, candidate }); },
    async quitAndInstall() {
      assertReaped(workerPid);
      installed = true;
    },
  };
  const update = createUpdateService({
    isPackaged: app.isPackaged,
    platform: process.platform,
    currentVersion: "1.0.0",
    createEngine: () => engine,
    now: () => new Date().toISOString(),
    querySessions: async () => [],
    verifyCandidate: async () => true,
    confirmInstall: async () => true,
    stopSidecar: () => runtime.stopSidecarForUpdate(10_000),
    restartSidecar: () => runtime.restartSidecarAfterUpdate(root),
    runInstall: (install) => runtime.runUpdate(install),
  });
  assert.equal((await update.check()).state, "available");
  assert.equal((await update.download()).state, "downloaded");
  const installing = update.requestInstall();
  try {
    await Promise.race([
      gate.received,
      installing.then(() => { throw new Error("updater finished before requesting settlement"); }),
    ]);
    await sidecar.waitForCleanExit();
    // Let the coordinator finish its promise chain if a regression has
    // already authorized the install without the withheld HTTP response.
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(runtime.getLifecycle().state, "closing");
    assert.deepEqual(sidecar.shutdowns.at(-1), { status: 200, json: { settled: true } });
    assert.equal(installed, false, "installer must wait even after the exact sidecar exits");
  } finally {
    gate.release();
  }
  assert.equal((await installing).state, "installing");
  assert.equal(installed, true);
}

async function recoverForcedWorkspace(replacement, workspace, receiptPath) {
  assert.ok(receiptPath, "supervisor custody is missing");
  const recovery = await readRecoveryReceipt(receiptPath);
  assert.deepEqual(recovery, { sidecarExited: true, workerExited: true, activeJobMembers: 0 });
  await replacement.lifecycle.start(workspace);
  assert.equal((await replacement.adopt(workspace)).status, 200);
}

async function readRecoveryReceipt(path) {
  const deadline = performance.now() + 8000;
  for (;;) {
    try {
      return JSON.parse(fs.readFileSync(path, "utf8"));
    } catch (error) {
      if (error.code !== "ENOENT" || performance.now() >= deadline) throw error;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
  }
}

async function closeChildren() {
  await Promise.all([...children].map((child) => new Promise((resolve) => {
    child.once("exit", resolve);
    if (child.exitCode !== null || child.signalCode !== null) resolve();
    else child.kill();
  })));
}

async function exerciseNativeBeforeQuit(receipt) {
  const quitPath = join(root, "workspace-quit");
  fs.mkdirSync(quitPath);
  const path = fs.realpathSync.native(quitPath);
  const final = makeSidecar(qualificationBinary, true);
  await final.open(path);
  const worker = await final.desktop(START);
  assert.equal(worker.status, 200, worker.text);
  let disposedAfterSettlement = false;
  registerWorkspaceQuit(app, () => final.runtime.quit(), () => {
    disposedAfterSettlement = true;
    final.runtime.dispose();
  });
  app.once("will-quit", () => {
    assert.equal(disposedAfterSettlement, true);
    assert.equal(final.shutdowns.length, 1);
    assert.equal(final.shutdowns[0].json.settled, true);
    assertReaped(worker.json.pid);
    receipt.scenarios.nativeBeforeQuitSettles = true;
    fs.writeFileSync(receiptPath, JSON.stringify(receipt), { flag: "wx" });
  });
  app.quit();
}

app.whenReady()
  .then(main)
  .then(async (receipt) => {
    await closeChildren();
    await exerciseNativeBeforeQuit(receipt);
  })
  .catch(async (error) => {
    console.error(error);
    await closeChildren();
    app.exit(1);
  });
