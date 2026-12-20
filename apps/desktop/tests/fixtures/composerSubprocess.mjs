import assert from "node:assert/strict";
import { assertShellSubprocess, classifyShellSubprocessTimeout, runShellSubprocess } from "./shellSubprocess.mjs";

export const progress = stage => console.error("[shell-fixture]", stage);

export function trackComposerExit(app) {
  app.on("will-quit", () => progress("app will-quit"));
  app.on("quit", (_event, code) => progress(`app quit: ${code}`));
  process.on("exit", code => progress(`process exit: ${code}`));
}

export async function runComposerSubprocess(command, args, env, logDir) {
  const result = await runShellSubprocess(command, args, { env, timeout: 30000, logDir });
  assertShellSubprocess(result);
  const passed = result.stderr.indexOf("[shell-fixture] composer assertions passed");
  assert.ok(passed >= 0, "missing composer completion marker");
  // Window destruction also counts as work, so check only the pre-teardown log.
  const duringChecks = classifyShellSubprocessTimeout({
    lifecycle: result.lifecycle,
    stderr: result.stderr.slice(0, passed),
  });
  assert.equal(duringChecks.markers.startup, true);
  assert.equal(duringChecks.boundary, "renderer-work-watchdog");
  assert.equal(classifyShellSubprocessTimeout(result).boundary, "post-quit-marker-watchdog");
}
