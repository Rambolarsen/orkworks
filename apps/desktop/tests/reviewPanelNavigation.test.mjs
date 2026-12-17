import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

const require = createRequire(import.meta.url);
function shimRequire(id) {
  if (id === "react-markdown") {
    return ({ children }) => createElement("div", { "data-markdown": "true" }, children);
  }
  if (id === "remark-gfm") {
    return () => {};
  }
  return require(id);
}

async function loadComponent(relativePath) {
  const result = await build({
    entryPoints: [fileURLToPath(new URL(relativePath, import.meta.url))],
    bundle: true,
    write: false,
    platform: "node",
    format: "cjs",
    packages: "external",
  });
  const mod = { exports: {} };
  new Function("require", "module", "exports", result.outputFiles[0].text)(shimRequire, mod, mod.exports);
  return mod.exports;
}

const reviewMod = await loadComponent("../src/components/ReviewPanel.tsx");
const gitChangesMod = await loadComponent("../src/components/GitChangesPanel.tsx");
const ReviewPanel = reviewMod.default;

test("ReviewPanel renders Design | Plan step switcher only when both steps are available", () => {
  const baseProps = {
    sessionId: "s1",
    content: "# Implementation Plan\n",
    documentIdentity: { kind: "implementation", selectionId: "sel-1", artifactId: "art-1" },
    loading: false,
    error: false,
    changed: false,
    canRequest: false,
    onRefresh() {},
    onRequest: async () => {},
    onSelectStep() {},
  };

  const bothHtml = renderToStaticMarkup(createElement(ReviewPanel, {
    ...baseProps,
    availableSteps: ["design", "implementation"],
  }));
  assert.match(bothHtml, /aria-label="Document step"/);
  assert.match(bothHtml, /data-review-step="design"[^>]*aria-pressed="false"|aria-pressed="false"[^>]*data-review-step="design"/);
  assert.match(bothHtml, /data-review-step="implementation"[^>]*aria-pressed="true"|aria-pressed="true"[^>]*data-review-step="implementation"/);

  const singleHtml = renderToStaticMarkup(createElement(ReviewPanel, {
    ...baseProps,
    availableSteps: ["implementation"],
  }));
  assert.doesNotMatch(singleHtml, /data-review-step=/);

  const omittedHtml = renderToStaticMarkup(createElement(ReviewPanel, baseProps));
  assert.doesNotMatch(omittedHtml, /data-review-step=/);
});

test("GitChangesPanel file stepping helper resolves previous/next paths and boundaries", () => {
  const files = [{ path: "a.ts" }, { path: "b.ts" }, { path: "c.ts" }];
  assert.deepEqual(gitChangesMod.resolveFileStepNavigation(files, "a.ts"), {
    index: 0,
    total: 3,
    prevPath: null,
    nextPath: "b.ts",
  });
  assert.deepEqual(gitChangesMod.resolveFileStepNavigation(files, "b.ts"), {
    index: 1,
    total: 3,
    prevPath: "a.ts",
    nextPath: "c.ts",
  });
  assert.deepEqual(gitChangesMod.resolveFileStepNavigation(files, "c.ts"), {
    index: 2,
    total: 3,
    prevPath: "b.ts",
    nextPath: null,
  });
  assert.equal(gitChangesMod.resolveFileStepNavigation([{ path: "only.ts" }], "only.ts"), null);
  assert.equal(gitChangesMod.resolveFileStepNavigation(files, "missing.ts"), null);
});
