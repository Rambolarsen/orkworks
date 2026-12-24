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
      return await responseFactory();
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

test("CodingToolUsage renders structured tool sections with icons, grouped unavailable rows, progress bars, and tones", async (t) => {
  const tools = [
    harness("custom", "Custom"),
    harness("codex", "Codex"),
    harness("opencode", "OpenCode"),
    harness("antigravity", "Antigravity CLI"),
    harness("copilot", "GitHub Copilot CLI"),
    harness("claude-code", "Claude Code"),
  ];
  let shouldFail = false;
  const { snapshot, nextFetchDone } = createHarness(t, tools, () => {
    if (shouldFail) return new Response(null, { status: 503 });
    return Response.json({
      codex: {
        observedAt: "2026-12-15T12:00:00Z",
        windows: [{ bucket: "codex", remainingPercent: 7, minutes: 10080, resetsAt: 1800000000 }],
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
          { bucket: "Premium interactions", remainingPercent: 22.4, minutes: null, resetsAt: 1800000000 },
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

  // Tools with usage readings come first (in relative order); unavailable tools group cleanly at the bottom.
  assert.deepEqual(
    toolItems.map((item) => item.key),
    ["codex", "antigravity", "copilot", "claude-code", "custom", "opencode"],
  );

  // Every tool renders a HarnessIcon and avoids the amber warning class on neutral metadata.
  assert.equal(findAll(loaded, (node) => node.type === "svg" && node.props?.className === "harness-icon").length, 6);
  assert.equal(findAll(loaded, (node) => node.props?.className?.includes("settings-config-status")).length, 0);

  const byKey = Object.fromEntries(toolItems.map((item) => [item.key, item]));

  // Codex: standalone window label, critical tone (<= 10%), progressbar, and reset <time> before Last checked <time>.
  const codexTimes = findAll(byKey.codex, (node) => node.type === "time");
  assert.equal(codexTimes.length, 2);
  assert.equal(codexTimes[0].props.dateTime, new Date(1800000000 * 1000).toISOString());
  assert.equal(codexTimes[1].props.dateTime, "2026-12-15T12:00:00Z");
  const codexBar = findAll(byKey.codex, (node) => node.props?.role === "progressbar")[0];
  assert.ok(codexBar, "Codex window should render a progressbar");
  assert.equal(codexBar.props["aria-valuenow"], 7);
  assert.match(findAll(byKey.codex, (n) => n.props?.className?.includes("settings-tool-usage-bar-fill"))[0].props.className, /--critical/);
  assert.match(text(byKey.codex), /7-day window/);
  assert.match(text(byKey.codex), /7% remaining/);
  assert.match(text(byKey.codex), /Resets /);
  assert.match(text(byKey.codex), /Last checked /);
  assert.doesNotMatch(text(byKey.codex), /codex/);

  // Antigravity: bucket name + compact period badge (7d / 5h), healthy tone, omits reset when null.
  const antigravityPeriods = findAll(byKey.antigravity, (n) => n.props?.className === "settings-tool-usage-window-period").map(text);
  assert.deepEqual(antigravityPeriods, ["7d", "5h"]);
  assert.match(text(byKey.antigravity), /Gemini Models/);
  assert.match(text(byKey.antigravity), /99\.1% remaining/);
  assert.match(text(byKey.antigravity), /Claude and GPT models/);
  assert.match(text(byKey.antigravity), /100% remaining/);
  assert.doesNotMatch(text(byKey.antigravity), /Reset time unavailable/);
  const antigravityBars = findAll(byKey.antigravity, (n) => n.props?.className?.includes("settings-tool-usage-bar-fill"));
  assert.equal(antigravityBars.length, 2);
  assert.match(antigravityBars[0].props.className, /--ok/);

  // Copilot: low tone (<= 25%) for Premium interactions, omits Quota window badge, no bar for Unlimited Chat.
  const copilotBars = findAll(byKey.copilot, (node) => node.props?.role === "progressbar");
  assert.equal(copilotBars.length, 1, "Unlimited quota window should not render a progressbar");
  assert.equal(copilotBars[0].props["aria-valuenow"], 22.4);
  assert.match(findAll(byKey.copilot, (n) => n.props?.className?.includes("settings-tool-usage-bar-fill"))[0].props.className, /--low/);
  assert.match(text(byKey.copilot), /Premium interactions/);
  assert.match(text(byKey.copilot), /22\.4% remaining/);
  assert.doesNotMatch(text(byKey.copilot), /Quota window/);
  assert.match(text(byKey.copilot), /Chat/);
  assert.match(text(byKey.copilot), /Unlimited/);

  // Claude Code: hides internal bucket id, shows standalone window labels.
  assert.match(text(byKey["claude-code"]), /5-hour window/);
  assert.match(text(byKey["claude-code"]), /87\.5% remaining/);
  assert.match(text(byKey["claude-code"]), /7-day window/);
  assert.match(text(byKey["claude-code"]), /76% remaining/);
  assert.doesNotMatch(text(byKey["claude-code"]), /claude-code/);

  // Unavailable tools render compact single-row unavailable metadata without progressbars.
  assert.match(text(byKey.custom), /Usage unavailable/);
  assert.equal(findAll(byKey.custom, (node) => node.props?.role === "progressbar").length, 0);
  assert.match(byKey.custom.props.className, /settings-tool-usage-tool--unavailable/);

  // Failure clears stale readings and shows error banner.
  shouldFail = true;
  const waitSecond = nextFetchDone();
  findAll(loaded, (node) => node.type === "button")[0].props.onClick();
  await waitSecond();
  const failed = snapshot();
  assert.match(text(failed), /Couldn’t refresh usage\. Try again\./);
  assert.doesNotMatch(text(failed), /Premium interactions/);
  assert.equal(
    findAll(failed, (n) => n.props?.className?.includes("settings-tool-usage-status--error")).length,
    1,
  );
});

test("CodingToolUsage formats compact dates with tooltips and handles invalid dates, out-of-range percents, and empty windows", async (t) => {
  const now = new Date();
  const todayReset = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 20, 0);
  const todayObserved = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 18, 22, 0);
  const sameYearMonth = now.getMonth() === 0 ? 5 : 0;
  const sameYearReset = new Date(now.getFullYear(), sameYearMonth, 15, 9, 15, 0);
  const nextYearReset = new Date(now.getFullYear() + 1, 0, 1, 1, 0, 0);

  const fullFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  const sameYearFmt = new Intl.DateTimeFormat(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
  const timeFmt = new Intl.DateTimeFormat(undefined, { timeStyle: "short" });

  const tools = [
    harness("antigravity", "Antigravity CLI"),
    harness("codex", "Codex"),
    harness("copilot", "GitHub Copilot CLI"),
  ];
  const { snapshot, nextFetchDone } = createHarness(t, tools, () =>
    Response.json({
      antigravity: {
        observedAt: todayObserved.toISOString(),
        windows: [
          {
            bucket: "Today Bucket",
            remainingPercent: 125,
            minutes: 45,
            resetsAt: Math.floor(todayReset.getTime() / 1000),
          },
          {
            bucket: "Same Year Bucket",
            remainingPercent: -5,
            minutes: 300,
            resetsAt: Math.floor(sameYearReset.getTime() / 1000),
          },
          {
            bucket: "Next Year Bucket",
            remainingPercent: "not-a-number",
            minutes: 10080,
            resetsAt: Math.floor(nextYearReset.getTime() / 1000),
          },
        ],
      },
      codex: {
        observedAt: "not-a-date",
        windows: [
          { bucket: "codex", remainingPercent: 50, minutes: 300, resetsAt: 1e20 },
        ],
      },
      copilot: {
        observedAt: todayObserved.toISOString(),
        windows: [],
      },
    }),
  );

  const initial = snapshot();
  const waitFetch = nextFetchDone();
  findAll(initial, (node) => node.type === "button")[0].props.onClick();
  await waitFetch();

  const loaded = snapshot();
  const toolItems = findAll(
    loaded,
    (node) => node.type === "ul" && node.props?.className === "settings-tool-usage-tools",
  )[0].props.children;
  const byKey = Object.fromEntries(toolItems.map((item) => [item.key, item]));

  // Compact dates + full tooltips: today reset has "Today, ...", same-year omits year, cross-year keeps year, today observedAt omits date.
  const agTimes = findAll(byKey.antigravity, (node) => node.type === "time");
  assert.equal(agTimes.length, 4);
  assert.equal(text(agTimes[0]), `Today, ${timeFmt.format(todayReset)}`);
  assert.equal(agTimes[0].props.title, fullFmt.format(todayReset));
  assert.equal(text(agTimes[1]), sameYearFmt.format(sameYearReset));
  assert.equal(agTimes[1].props.title, fullFmt.format(sameYearReset));
  assert.equal(text(agTimes[2]), fullFmt.format(nextYearReset));
  assert.equal(agTimes[2].props.title, fullFmt.format(nextYearReset));
  assert.equal(text(agTimes[3]), timeFmt.format(todayObserved));
  assert.equal(agTimes[3].props.title, fullFmt.format(todayObserved));

  // Clamped percentages + non-hour minute badge ("45m"): 125 -> 100% (ok), -5 -> 0% (critical), NaN -> 0% (critical).
  const agPeriods = findAll(byKey.antigravity, (n) => n.props?.className === "settings-tool-usage-window-period").map(text);
  assert.deepEqual(agPeriods, ["45m", "5h", "7d"]);
  const agBars = findAll(byKey.antigravity, (node) => node.props?.role === "progressbar");
  assert.deepEqual(
    agBars.map((bar) => bar.props["aria-valuenow"]),
    [100, 0, 0],
  );
  const agValues = findAll(byKey.antigravity, (n) => n.props?.className?.includes("settings-tool-usage-window-value")).map(text);
  assert.deepEqual(agValues, ["100% remaining", "0% remaining", "0% remaining"]);

  // Invalid observedAt / resetsAt do not throw and omit invalid <time> elements.
  assert.equal(findAll(byKey.codex, (node) => node.type === "time").length, 0);
  assert.match(text(byKey.codex), /50% remaining/);
  assert.doesNotMatch(text(byKey.codex), /Last checked/);
  assert.doesNotMatch(text(byKey.codex), /Resets/);

  // Empty windows array omits the nested windows <ul> so no dead grid row is created.
  assert.equal(findAll(byKey.copilot, (n) => n.props?.className === "settings-tool-usage-windows").length, 0);
  assert.match(text(byKey.copilot), /Last checked/);
});

test("CodingToolUsage distinguishes pre-check, in-flight refresh, and failed refresh states", async (t) => {
  const tools = [
    harness("custom", "Custom"),
    harness("codex", "Codex"),
  ];
  let pendingResolve;
  let fetchStarted;
  let resetFetchStarted = () => {
    fetchStarted = new Promise((r) => {
      pendingResolve = null;
      resolveFetchStarted = r;
    });
  };
  let resolveFetchStarted;
  resetFetchStarted();

  const { snapshot, nextFetchDone } = createHarness(t, tools, () => {
    resolveFetchStarted();
    return new Promise((resolve) => {
      pendingResolve = resolve;
    });
  });

  // 1. Pre-check state: calm prompt, no tool list or misleading "Usage unavailable".
  const initial = snapshot();
  assert.match(text(initial), /Select Refresh to check remaining allowance\./);
  assert.doesNotMatch(text(initial), /Usage unavailable/);
  assert.equal(
    findAll(initial, (node) => node.type === "ul" && node.props?.className?.includes("settings-tool-usage-tools")).length,
    0,
  );

  // 2. First refresh in flight: status text only, disabled Refresh button, no tool list or pre-check prompt.
  const waitFirst = nextFetchDone();
  findAll(initial, (node) => node.type === "button")[0].props.onClick();
  await fetchStarted;
  const firstInFlight = snapshot();
  assert.match(text(firstInFlight), /Refreshing usage…/);
  assert.doesNotMatch(text(firstInFlight), /Select Refresh to check remaining allowance\./);
  assert.doesNotMatch(text(firstInFlight), /Usage unavailable/);
  assert.equal(findAll(firstInFlight, (node) => node.type === "button")[0].props.disabled, true);
  assert.equal(
    findAll(firstInFlight, (node) => node.type === "ul" && node.props?.className?.includes("settings-tool-usage-tools")).length,
    0,
  );

  pendingResolve(
    Response.json({
      codex: {
        observedAt: "2026-12-15T12:00:00Z",
        windows: [{ bucket: "codex", remainingPercent: 80, minutes: 300, resetsAt: 1800000000 }],
      },
    }),
  );
  await waitFirst();

  const loaded = snapshot();
  const loadedList = findAll(
    loaded,
    (node) => node.type === "ul" && node.props?.className?.includes("settings-tool-usage-tools"),
  )[0];
  assert.ok(loadedList, "Loaded state should render the tool list");
  assert.equal(loadedList.props["aria-busy"], undefined);
  assert.doesNotMatch(loadedList.props.className, /settings-tool-usage-tools--refreshing/);
  assert.deepEqual(
    loadedList.props.children.map((item) => item.key),
    ["codex", "custom"],
  );

  // 3. Subsequent refresh in flight: preserves dimmed previous readings and sorted order without jumping.
  resetFetchStarted();
  const waitSecond = nextFetchDone();
  findAll(loaded, (node) => node.type === "button")[0].props.onClick();
  await fetchStarted;
  const secondInFlight = snapshot();
  assert.match(text(secondInFlight), /Refreshing usage…/);
  assert.match(text(secondInFlight), /80% remaining/);
  const refreshingList = findAll(
    secondInFlight,
    (node) => node.type === "ul" && node.props?.className?.includes("settings-tool-usage-tools"),
  )[0];
  assert.ok(refreshingList, "Subsequent refresh should keep previous readings visible while in flight");
  assert.match(refreshingList.props.className, /settings-tool-usage-tools--refreshing/);
  assert.equal(refreshingList.props["aria-busy"], true);
  assert.deepEqual(
    refreshingList.props.children.map((item) => item.key),
    ["codex", "custom"],
  );

  // 4. Refresh failure: clears stale readings and shows only the error status (no misleading Usage unavailable rows).
  pendingResolve(new Response(null, { status: 503 }));
  await waitSecond();
  const failed = snapshot();
  assert.match(text(failed), /Couldn’t refresh usage\. Try again\./);
  assert.doesNotMatch(text(failed), /80% remaining/);
  assert.doesNotMatch(text(failed), /Usage unavailable/);
  assert.doesNotMatch(text(failed), /Select Refresh to check remaining allowance\./);
  assert.equal(
    findAll(failed, (node) => node.type === "ul" && node.props?.className?.includes("settings-tool-usage-tools")).length,
    0,
  );
});

test("CodingToolUsage accepts only previously displayed verified stale readings", async (t) => {
  const t1 = "2026-12-15T12:00:00Z";
  const t2 = "2026-12-15T13:00:00Z";
  const quota = (bucket, remainingPercent, observedAt, stale = false) => ({
    observedAt, stale, windows: [{ bucket, remainingPercent, minutes: 300, resetsAt: null }],
  });
  const codex = quota("codex", 75, t1);
  const copilot = quota("Premium interactions", 60, t1);
  let response;
  const tools = [harness("codex", "Codex"), harness("copilot", "GitHub Copilot")];
  const { snapshot, nextFetchDone } = createHarness(t, tools, () => response);
  async function refresh(next) {
    response = next;
    const done = nextFetchDone();
    findAll(snapshot(), (node) => node.type === "button")[0].props.onClick();
    await done();
    return snapshot();
  }
  // A new panel must not show a stale reading it did not previously display.
  let tree = await refresh(Response.json({ codex: { ...codex, stale: true }, copilot: null }));
  assert.doesNotMatch(text(tree), /75% remaining/);
  tree = await refresh(Response.json({ codex, copilot }));
  assert.match(text(tree), /75% remaining/);
  tree = await refresh(Response.json({
    codex: { ...codex, stale: true },
    copilot: quota("Premium interactions", 50, t2),
  }));
  assert.match(text(tree), /Stale.*75% remaining/);
  assert.match(text(tree), /50% remaining/);
  assert.doesNotMatch(text(tree), /Couldn’t refresh usage/);
  const rows = findAll(tree, (node) => node.type === "ul" && node.props?.className === "settings-tool-usage-tools")[0].props.children;
  assert.equal(findAll(rows[0], (node) => node.type === "time")[0].props.dateTime, t1);
  assert.equal(findAll(rows[1], (node) => node.type === "time")[0].props.dateTime, t2);
  tree = await refresh(new Response(null, { status: 503 }));
  assert.doesNotMatch(text(tree), /75% remaining|50% remaining/);
  tree = await refresh(Response.json({ codex: { ...codex, stale: true }, copilot: null }));
  assert.doesNotMatch(text(tree), /75% remaining/);
});
