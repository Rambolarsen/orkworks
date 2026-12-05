import test from "node:test";
import assert from "node:assert/strict";
import { classifyPreviewLink } from "../src/documentPreviewLinks.ts";

test("preview links permit only local anchors and deliberate HTTP(S) navigation", () => {
  assert.deepEqual(classifyPreviewLink("#requirements"), { kind: "anchor", href: "#requirements" });
  assert.deepEqual(classifyPreviewLink("https://example.com/spec"), { kind: "external", href: "https://example.com/spec" });
  assert.deepEqual(classifyPreviewLink("HTTP://example.com"), { kind: "external", href: "HTTP://example.com" });
  for (const href of ["../plan.md", "/specs/plan.md", "file:///tmp/plan.md", "javascript:alert(1)", "data:text/html,x", "//example.com", ""]) {
    assert.deepEqual(classifyPreviewLink(href), { kind: "inert" });
  }
});
