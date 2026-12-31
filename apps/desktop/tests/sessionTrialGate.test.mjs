import assert from "node:assert/strict";
import test from "node:test";
import { build } from "esbuild";
import desktopConfig from "../vite.config.mjs";

test("neither desktop development nor release enables the session trial", async () => {
  for (const options of [
    { command: "serve", mode: "development" },
    { command: "build", mode: "production" },
  ]) {
    const { define } = desktopConfig(options);
    assert.equal(define.__ORKLORE_SESSION_TRIAL__, "false");
    const result = await build({
      entryPoints: ["src/useSessionTrial.tsx"], bundle: true, write: false,
      format: "esm", packages: "external", define, minify: true,
    });
    assert.doesNotMatch(result.outputFiles[0].text, /startSessionTrial|onSessionTrial|stopSessionTrial/);
  }
});
