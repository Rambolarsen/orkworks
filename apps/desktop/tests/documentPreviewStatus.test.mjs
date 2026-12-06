import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

const require = createRequire(import.meta.url);
const bundle = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/DocumentPreview.tsx", import.meta.url))],
  // Bundle ESM-only Markdown dependencies into the CommonJS fixture,
  // while sharing React with the server renderer.
  bundle: true, write: false, platform: "node", format: "cjs", external: ["react", "react-dom"],
});
const mod = { exports: {} };
new Function("require", "module", "exports", bundle.outputFiles[0].text)(require, mod, mod.exports);
const DocumentPreview = mod.exports.default;
const target = { sessionId: "coding", generation: 1, kind: "design", selectionId: "selected", title: "Design" };
const document = { ...target, artifactId: "artifact", content: "# Cached document" };
const base = { target, document, loading: false, error: null, disconnected: false, activation: 0 };
const render = changes => renderToStaticMarkup(createElement(DocumentPreview, {
  preview: { ...base, ...changes }, position: { current: null }, onRefresh() {}, onOpenReview() {},
}));

test("preview status messages retain their roles and precedence over cached content", () => {
  for (const [changes, role, text] of [
    [{ disconnected: true, loading: true, error: "unexpected" }, "alert", "The backend is disconnected. The document will reload when it reconnects."],
    [{ loading: true, error: "unavailable" }, "status", "Loading document…"],
    [{ error: "unavailable" }, "alert", "This document is unavailable. Refresh to try again."],
    [{ error: "unexpected" }, "alert", "The document could not be loaded. Refresh to try again."],
    [{ document: null, target: null }, undefined, "No document selected."],
  ]) {
    const html = render(changes);
    const roleAttribute = role ? ` role="${role}"` : "";
    assert.ok(html.includes(`<p${roleAttribute} class="document-preview-status">${text}</p>`), text);
    assert.doesNotMatch(html, /data-document-preview-content|Cached document/);
  }
});

test("valid and empty documents render separately from preview status", () => {
  assert.match(render({}), /<h1>Cached document<\/h1>/);
  const empty = render({ document: { ...document, content: " " } });
  assert.match(empty, /data-document-preview-content/);
  assert.match(empty, /This document is empty\./);
  assert.doesNotMatch(empty, /document-preview-status/);
});
