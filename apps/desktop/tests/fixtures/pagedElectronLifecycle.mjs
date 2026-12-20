import assert from "node:assert/strict";
import { assertShellSubprocess, classifyShellSubprocessTimeout } from "./shellSubprocess.mjs";

const success = "assertions passed; exiting app: 0";

export function trackPagedExit(app, progress) {
  app.on("will-quit", () => progress("app will-quit"));
  app.on("quit", (_event, code) => progress(`app quit: ${code}`));
  process.on("exit", code => progress(`process exit: ${code}`));
  return code => {
    progress(code === 0 ? success : `exiting app: ${code}`);
    app.exit(code);
  };
}

export function assertPagedSubprocess(result) {
  assertShellSubprocess(result);
  const { markers, boundary } = classifyShellSubprocessTimeout(result);
  assert.ok(markers.work, "missing paged renderer marker");
  assert.ok(markers.exitingApp && result.stderr.includes(success), "missing paged exit marker");
  assert.equal(boundary, "post-quit-marker-watchdog");
}
