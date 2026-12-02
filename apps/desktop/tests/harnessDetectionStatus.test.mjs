import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";

const require = createRequire(import.meta.url);
const bundle = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/HarnessDetectionStatus.tsx", import.meta.url))],
  bundle: true,
  write: false,
  platform: "node",
  format: "cjs",
  packages: "external",
  jsx: "automatic",
});

test("coding tool detection shows the correct status label and dot in every state", () => {
  for (const [result, text, detected] of [
    [null, "Checking…", false],
    [{ ok: false, error: "Unavailable" }, "Unknown", false],
    [{ ok: true, status: { toolDetected: true } }, "Detected", true],
    [{ ok: true, status: { toolDetected: false } }, "Not detected", false],
  ]) {
    const mod = { exports: {} };
    const react = { ...React, useState: () => [result, () => {}], useEffect: () => {} };
    const customRequire = id => id === "react" ? react : require(id);
    new Function("require", "module", "exports", bundle.outputFiles[0].text)(customRequire, mod, mod.exports);
    const html = renderToStaticMarkup(React.createElement(mod.exports.default, { harnessId: "codex" }));
    assert.ok(html.includes(`aria-label="Coding tool detection status: ${text}"`));
    assert.ok(html.includes(`class="harness-detection-text">${text}</span>`));
    assert.equal(html.includes("harness-detection-dot--ok"), detected);
    assert.ok(html.includes('role="status"'));
    assert.ok(html.includes('aria-live="polite"'));
  }
});
