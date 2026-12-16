import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import * as React from "react";

const require = createRequire(import.meta.url);
const compiled = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/CodingToolUsage.tsx", import.meta.url))],
  bundle: true,
  write: false,
  platform: "node",
  format: "cjs",
  packages: "external",
});

function harness(id, name) {
  return {
    id,
    name,
    retired: false,
    origin: "builtin",
    profile: null,
    compatibility: { profile: null, sessionSignals: null, integration: null },
    launch: { kind: "command-template", command: id, args: [], modelPrefix: null },
    defaultModel: null,
    resume: null,
    models: null,
    peon: null,
    capacity: null,
    sessionSignals: null,
    integration: null,
    voice: null,
  };
}

function render(element) {
  if (Array.isArray(element)) return element.map(render);
  if (!element || typeof element !== "object") return element;
  if (typeof element.type === "function") {
    return render(element.type(element.props));
  }
  if (element.props && "children" in element.props) {
    return { ...element, props: { ...element.props, children: render(element.props.children) } };
  }
  return element;
}

function findAll(tree, predicate) {
  if (Array.isArray(tree)) return tree.flatMap((item) => findAll(item, predicate));
  if (!tree || typeof tree !== "object") return [];
  const matches = predicate(tree) ? [tree] : [];
  return [...matches, ...findAll(tree.props?.children, predicate)];
}

function text(tree) {
  if (Array.isArray(tree)) return tree.map(text).join("");
  if (tree && typeof tree === "object") return text(tree.props?.children);
  return tree == null || typeof tree === "boolean" ? "" : String(tree);
}

function createHarness(t, tools, responseFactory) {
  const states = [];
  const refs = [];
  let stateIndex = 0;
  let refIndex = 0;
  let cleanups = [];

  const reactStub = {
    ...React,
    useState(initial) {
      const idx = stateIndex++;
      if (!(idx in states)) {
        states[idx] = typeof initial === "function" ? initial() : initial;
      }
      return [
        states[idx],
        (next) => {
          states[idx] = typeof next === "function" ? next(states[idx]) : next;
        },
      ];
    },
    useRef(initial) {
      const idx = refIndex++;
      if (!(idx in refs)) refs[idx] = { current: initial };
      return refs[idx];
    },
    useEffect(fn) {
      const cleanup = fn();
      if (typeof cleanup === "function") cleanups.push(cleanup);
    },
  };

  const mod = { exports: {} };
  const fn = new Function("exports", "require", "module", compiled.outputFiles[0].text);
  fn(mod.exports, (id) => (id === "react" ? reactStub : require(id)), mod);
  const CodingToolUsage = mod.exports.default;

  const previousWindow = globalThis.window;
  globalThis.window = {
    orkworks: {
      getBackendUrl: async () => "http://fixture",
    },
  };
  let resolveFetchDone;
  let fetchDone = new Promise((r) => { resolveFetchDone = r; });
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(url, "http://fixture/harnesses/usage/refresh");
    assert.equal(options?.method, "POST");
    try {
      return responseFactory();
    } finally {
      queueMicrotask(() => resolveFetchDone());
    }
  });
  function nextFetchDone() {
    fetchDone = new Promise((r) => { resolveFetchDone = r; });
    return () => fetchDone.then(() => new Promise((r) => setTimeout(r, 0)));
  }
  t.after(() => {
    for (const cleanup of cleanups) cleanup();
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  });

  function snapshot() {
    stateIndex = 0;
    refIndex = 0;
    return render(React.createElement(CodingToolUsage, { tools }));
  }

  return { snapshot, nextFetchDone };
}

test("CodingToolUsage renders Codex, Antigravity (omitting null reset), Copilot (Unlimited and null minutes), and unavailable tools", async (t) => {
  const tools = [
    harness("codex", "Codex"),
    harness("antigravity", "Antigravity CLI"),
    harness("copilot", "GitHub Copilot CLI"),
    harness("claude-code", "Claude Code"),
    harness("aider", "Aider"),
  ];
  let shouldFail = false;
  const { snapshot, nextFetchDone } = createHarness(t, tools, () => {
    if (shouldFail) return new Response(null, { status: 503 });
    return Response.json({
      codex: {
        observedAt: "2026-12-15T12:00:00Z",
        windows: [{ bucket: "codex", remainingPercent: 75, minutes: 300, resetsAt: 1800000000 }],
      },
      antigravity: {
        observedAt: "2026-12-15T12:00:00Z",
        windows: [
          { bucket: "Gemini Models", remainingPercent: 99.1, minutes: 10080, resetsAt: 1800000000 },
          { bucket: "Claude and GPT models", remainingPercent: 100, minutes: 300, resetsAt: null },
        ],
      },
      copilot: {
        observedAt: "2026-12-15T12:00:00Z",
        windows: [
          { bucket: "Premium interactions", remainingPercent: 39.7, minutes: null, resetsAt: 1800000000 },
          { bucket: "Chat", remainingPercent: 100, minutes: null, resetsAt: null, unlimited: true },
        ],
      },
      "claude-code": {
        observedAt: "2026-12-15T11:55:00Z",
        windows: [
          { bucket: "claude-code", remainingPercent: 87.5, minutes: 300, resetsAt: 1800000000 },
          { bucket: "claude-code", remainingPercent: 76, minutes: 10080, resetsAt: null },
        ],
      },
    });
  });

  const initial = snapshot();
  const refreshButton = findAll(initial, (node) => node.type === "button")[0];
  assert.ok(refreshButton, "Refresh button should render");
  const waitFirst = nextFetchDone();
  refreshButton.props.onClick();
  await waitFirst();

  const loaded = snapshot();
  const toolItems = findAll(
    loaded,
    (node) => node.type === "ul" && node.props?.className === "settings-tool-usage-tools",
  )[0].props.children;
  const byTool = Object.fromEntries(toolItems.map((item) => [item.key, text(item)]));

  assert.match(byTool.codex, /5-hour window · 75% remaining · Resets /);
  assert.match(byTool.antigravity, /Gemini Models · 7-day window · 99\.1% remaining · Resets /);
  assert.match(byTool.antigravity, /Claude and GPT models · 5-hour window · 100% remaining/);
  assert.doesNotMatch(byTool.antigravity, /Reset time unavailable/);
  assert.match(byTool.copilot, /Premium interactions · 39\.7% remaining · Resets /);
  assert.doesNotMatch(byTool.copilot, /Quota window/);
  assert.match(byTool.copilot, /Chat · Unlimited/);
  assert.match(byTool["claude-code"], /5-hour window · 87\.5% remaining · Resets /);
  assert.match(byTool["claude-code"], /7-day window · 76% remaining/);
  assert.doesNotMatch(byTool["claude-code"], /claude-code ·/);
  assert.match(byTool.aider, /Usage unavailable/);

  shouldFail = true;
  const waitSecond = nextFetchDone();
  findAll(loaded, (node) => node.type === "button")[0].props.onClick();
  await waitSecond();
  const failed = snapshot();
  assert.match(text(failed), /Couldn’t refresh usage\. Try again\./);
  assert.doesNotMatch(text(failed), /Premium interactions/);
});
