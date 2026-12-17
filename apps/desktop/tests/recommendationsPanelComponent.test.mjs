import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import * as React from "react";

import { isUnverifiedAdvice, unverifiedAdviceWarning } from "../src/advice.ts";
import { buildFixPromptDraft, buildRecommendationAcceptOptions } from "../src/taskmaster.ts";

const require = createRequire(import.meta.url);

const CANONICAL_CONCEPTS = [
  "context-discovery",
  "progressive-disclosure",
  "instruction-scoping",
  "architecture-awareness",
  "domain-knowledge",
  "environment-reproducibility",
  "tool-accessibility",
  "task-decomposition",
  "verification",
  "observability",
  "change-safety",
  "feedback-loops",
  "durable-memory",
  "human-oversight",
];

const compiled = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/RecommendationsPanel.tsx", import.meta.url))],
  bundle: true,
  write: false,
  platform: "node",
  format: "cjs",
  packages: "external",
});

function sampleConceptRatings(overrides = {}) {
  return CANONICAL_CONCEPTS.map((conceptId, index) => {
    const custom = overrides[conceptId];
    if (custom !== undefined) {
      return {
        conceptId,
        maturity: custom.maturity,
        rationale: custom.rationale ?? `Observed evidence for ${conceptId}.`,
        nextStep: custom.nextStep !== undefined ? custom.nextStep : (custom.maturity === 4 ? null : `Strengthen ${conceptId}.`),
        evidencePaths: custom.evidencePaths ?? ["AGENTS.md"],
      };
    }
    return {
      conceptId,
      maturity: (index % 3) + 1,
      rationale: `Observed evidence for ${conceptId}.`,
      nextStep: `Strengthen ${conceptId}.`,
      evidencePaths: ["AGENTS.md"],
    };
  });
}

function makeSnapshot(overrides = {}) {
  return {
    id: "snap-latest",
    startedAt: "2026-12-06T08:00:00Z",
    completedAt: "2026-12-06T08:01:00Z",
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    gitHead: "abcdef1234567890",
    bundleVersion: "brain-5",
    summary: "Strong agent docs with room to improve verification.",
    concepts: sampleConceptRatings(),
    coverage: 14,
    overallScore: 74,
    recommendationIds: ["rec-brain-1"],
    ...overrides,
  };
}

function makeBrainRecommendation(overrides = {}) {
  return {
    id: "rec-brain-1",
    workspaceId: "/workspace",
    chainId: "brain:v2:verification:add-verify-script",
    chainDepth: 0,
    type: "improve_workflow",
    status: "proposed",
    priority: "high",
    title: "Add deterministic verification script",
    summary: "Add a single repo-level verify script agents can run before committing.",
    reason: [
      "Improves Brain readiness concepts: verification, change-safety.",
      "Add a single repo-level verify script agents can run before committing.",
      "Verification: Run bash scripts/verify-repo.sh",
    ],
    evidence: [],
    repositoryEvidence: [
      { path: "scripts/verify-repo.sh", sha256: "", excerpt: "", observedAt: "2026-12-06T08:01:00Z" },
      { path: "AGENTS.md", sha256: "", excerpt: "", observedAt: "2026-12-06T08:01:00Z" },
    ],
    knowledgeEvidence: [],
    sourceSessionIds: [],
    targetSessionId: null,
    suggestedHarnessId: null,
    suggestedModel: null,
    suggestedWorkingDirectory: null,
    suggestedPrompt: null,
    confidence: "high",
    requiresApproval: true,
    dedupeKey: "brain:v2:verification:add-verify-script",
    createdAt: "2026-12-06T08:01:00Z",
    updatedAt: "2026-12-06T08:01:00Z",
    expiresAt: null,
    workflowImprovement: {
      proposedImprovement: "Create scripts/verify-repo.sh and document it in AGENTS.md.",
      targetSurface: "test",
      observationIds: [],
      recurrenceCount: 0,
      affectedSessionIds: [],
      impact: "high",
      expectedBenefit: "Consistent pre-commit checks across coding sessions.",
      supersedesRecommendationId: null,
      dismissalWatermark: null,
    },
    brainAnalysis: {
      snapshotId: "snap-latest",
      gitHead: "abcdef1234567890",
      conceptIds: ["verification", "change-safety"],
      verificationHint: "Run bash scripts/verify-repo.sh",
    },
    rollupMemberIds: [],
    rollupMemberDedupeKeys: [],
    rollupGeneration: null,
    rolledUpBy: null,
    completionPacket: null,
    ...overrides,
  };
}

function makeObservationRecommendation(overrides = {}) {
  return {
    id: "rec-obs-1",
    workspaceId: "/workspace",
    chainId: "improve_workflow:v1:instructions:retry",
    chainDepth: 0,
    type: "improve_workflow",
    status: "proposed",
    priority: "medium",
    title: "Document pnpm-only rule in AGENTS.md",
    summary: "Sessions repeatedly tried npm before switching to pnpm.",
    reason: ["Repeated package manager friction across sessions."],
    evidence: [
      {
        observationId: "obs-1",
        sequence: 1,
        sessionId: "sess-1",
        kind: "repetition",
        description: "Used npm instead of pnpm",
        evidence: "npm test failed; switched to pnpm test",
        problemArea: "tooling",
        reportedImpact: "medium",
        source: "peon",
        confidence: 0.9,
        observedAt: "2026-12-05T10:00:00Z",
      },
      {
        observationId: "obs-2",
        sequence: 2,
        sessionId: "sess-2",
        kind: "repetition",
        description: "Used npm instead of pnpm again",
        evidence: "npm install failed; switched to pnpm install",
        problemArea: "tooling",
        reportedImpact: "medium",
        source: "peon",
        confidence: 0.9,
        observedAt: "2026-12-05T11:00:00Z",
      },
    ],
    repositoryEvidence: [],
    knowledgeEvidence: [],
    sourceSessionIds: ["sess-1", "sess-2"],
    targetSessionId: null,
    suggestedHarnessId: null,
    suggestedModel: null,
    suggestedWorkingDirectory: null,
    suggestedPrompt: null,
    confidence: "high",
    requiresApproval: true,
    dedupeKey: "improve_workflow:v1:instructions:retry",
    createdAt: "2026-12-05T11:00:00Z",
    updatedAt: "2026-12-05T11:00:00Z",
    expiresAt: null,
    workflowImprovement: {
      proposedImprovement: "State prominently in AGENTS.md to always use pnpm.",
      targetSurface: "instructions",
      observationIds: ["obs-1", "obs-2"],
      recurrenceCount: 2,
      affectedSessionIds: ["sess-1", "sess-2"],
      impact: "medium",
      expectedBenefit: "Avoid failed npm invocations.",
      supersedesRecommendationId: null,
      dismissalWatermark: null,
    },
    rollupMemberIds: [],
    rollupMemberDedupeKeys: [],
    rollupGeneration: null,
    rolledUpBy: null,
    completionPacket: null,
    ...overrides,
  };
}

function nodes(tree) {
  if (Array.isArray(tree)) return tree.flatMap(nodes);
  if (!tree || typeof tree !== "object") return [];
  return [tree, ...nodes(tree.props?.children)];
}

function text(tree) {
  if (typeof tree === "string" || typeof tree === "number") return String(tree);
  if (Array.isArray(tree)) {
    let out = "";
    for (let i = 0; i < tree.length; i++) {
      const part = text(tree[i]);
      if (!part) continue;
      const isPrimitive = typeof tree[i] === "string" || typeof tree[i] === "number";
      const prevPrimitive = i > 0 && (typeof tree[i - 1] === "string" || typeof tree[i - 1] === "number");
      if (out && !(isPrimitive && prevPrimitive)) out += " ";
      out += part;
    }
    return out;
  }
  if (!tree || typeof tree !== "object") return "";
  return text(tree.props?.children);
}

async function mountPanel(t, options = {}) {
  const workspacePath = options.workspacePath !== undefined ? options.workspacePath : "/workspace";
  let brainStatus = options.brainStatus ?? {
    workspacePath,
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    bundleVersion: "brain-5",
    run: null,
    latestSnapshot: makeSnapshot(),
    previousSnapshot: null,
    snapshots: [makeSnapshot()],
  };
  let toReviewItems = options.toReview ?? [makeBrainRecommendation(), makeObservationRecommendation()];
  let inProgressItems = options.inProgress ?? [];
  let historyItems = options.history ?? [];
  let expandedId = options.expandedRecommendationId ?? null;

  const calls = {
    getBrainAnalysis: 0,
    runBrainAnalysis: [],
    focusBrainAnalysis: [],
    cancelBrainAnalysis: [],
    openedRecommendations: [],
    inboxViews: [],
    detailReads: [],
    dismissed: [],
    fixed: [],
    drafted: [],
    settingsOpened: 0,
    privacySettingsOpened: 0,
    selectedSessions: [],
    legacyAdviceStatus: 0,
    legacyReadinessStatus: 0,
  };

  const intervals = new Map();
  let nextIntervalId = 1;
  const eventListeners = new Map();

  const previousWindow = globalThis.window;
  const previousDocument = globalThis.document;
  globalThis.document = { activeElement: null, body: {} };
  globalThis.window = {
    setInterval(fn, ms) {
      const id = nextIntervalId++;
      intervals.set(id, { fn, ms });
      return id;
    },
    clearInterval(id) {
      intervals.delete(id);
    },
    addEventListener(type, listener) {
      if (!eventListeners.has(type)) eventListeners.set(type, new Set());
      eventListeners.get(type).add(listener);
    },
    removeEventListener(type, listener) {
      eventListeners.get(type)?.delete(listener);
    },
    dispatchEvent(event) {
      for (const listener of [...(eventListeners.get(event.type) ?? [])]) {
        listener(event);
      }
      return true;
    },
    orkworks: {
      getBackendUrl: async () => "http://127.0.0.1:4321",
      getBrainAnalysis: async (ws) => {
        calls.getBrainAnalysis++;
        if (options.onGetBrainAnalysis) return options.onGetBrainAnalysis(ws);
        return structuredClone(brainStatus);
      },
      runBrainAnalysis: async (ws) => {
        calls.runBrainAnalysis.push(ws);
        if (options.onRunBrainAnalysis) return options.onRunBrainAnalysis(ws);
        return { outcome: "started", runId: "brain-run-1", reason: null };
      },
      focusBrainAnalysis: async (ws, req) => {
        calls.focusBrainAnalysis.push({ workspacePath: ws, ...req });
        if (options.onFocusBrainAnalysis) return options.onFocusBrainAnalysis(ws, req);
        return { outcome: "started", runId: "brain-run-focused", reason: null };
      },
      cancelBrainAnalysis: async (ws) => {
        calls.cancelBrainAnalysis.push(ws);
        if (options.onCancelBrainAnalysis) return options.onCancelBrainAnalysis(ws);
        return { cancelled: true, runId: "brain-run-1" };
      },
      getAdviceRecommendationInbox: async (ws, _baseUrl, view) => {
        calls.inboxViews.push(view);
        if (options.onGetInboxView) {
          await options.onGetInboxView(view);
        }
        const map = {
          "to-review": toReviewItems,
          "in-progress": inProgressItems,
          "needs-attention": [],
          "history": historyItems,
        };
        const list = map[view] ?? [];
        return {
          protocolVersion: 3,
          workspaceId: ws,
          view,
          totals: {
            toReview: toReviewItems.length,
            inProgress: inProgressItems.length,
            needsAttention: 0,
            history: historyItems.length,
          },
          recommendations: structuredClone(list),
          diagnostics: [],
          historyWindow: view === "history" ? { limit: 50, hasOlder: false } : null,
        };
      },
      getAdviceRecommendations: async () => ({
        protocolVersion: 3,
        recommendations: structuredClone([...toReviewItems, ...inProgressItems]),
        diagnostics: [],
      }),
      getAdviceRecommendation: async (_ws, _baseUrl, id) => {
        calls.detailReads.push(id);
        const found = [...toReviewItems, ...inProgressItems, ...historyItems].find((item) => item.id === id);
        if (!found) return { protocolVersion: 3, requestError: { status: 404 } };
        return { protocolVersion: 3, ...structuredClone(found) };
      },
      dismissAdviceRecommendation: async (_ws, id) => {
        calls.dismissed.push(id);
        if (options.failDismiss) throw new Error(options.failDismiss);
        const item = toReviewItems.find((entry) => entry.id === id);
        toReviewItems = toReviewItems.filter((entry) => entry.id !== id);
        if (item) historyItems = [{ ...item, status: "dismissed" }, ...historyItems];
        return { protocolVersion: 3 };
      },
      getAdviceRunStatus: async () => { calls.legacyAdviceStatus++; return { protocolVersion: 3 }; },
      getAdviceReadinessStatus: async () => { calls.legacyReadinessStatus++; return { protocolVersion: 3 }; },
    },
  };
  t.after(() => {
    globalThis.window = previousWindow;
    globalThis.document = previousDocument;
  });

  // Per-component-instance hook store so child functional components maintain independent state/effects.
  const instances = new Map();
  const pendingEffects = [];
  let currentSlot = null;
  let idCounter = 0;

  function getInstance(path) {
    let slot = instances.get(path);
    if (!slot) {
      slot = { values: [], deps: [], cleanups: [], memos: [], callbacks: [], stateIdx: 0, effectIdx: 0, memoIdx: 0, cbIdx: 0 };
      instances.set(path, slot);
    }
    return slot;
  }

  const hooks = {
    ...React,
    useId() {
      const slot = currentSlot;
      const idx = slot.stateIdx++;
      if (!(idx in slot.values)) slot.values[idx] = `test-id-${++idCounter}`;
      return slot.values[idx];
    },
    useRef(initial) {
      return hooks.useState({ current: initial })[0];
    },
    useState(initial) {
      const slot = currentSlot;
      const idx = slot.stateIdx++;
      if (!(idx in slot.values)) {
        slot.values[idx] = typeof initial === "function" ? initial() : initial;
      }
      return [
        slot.values[idx],
        (next) => {
          slot.values[idx] = typeof next === "function" ? next(slot.values[idx]) : next;
        },
      ];
    },
    useMemo(factory, deps) {
      const slot = currentSlot;
      const idx = slot.memoIdx++;
      if (!slot.memos[idx] || !deps || deps.some((v, i) => !Object.is(v, slot.memos[idx].deps[i]))) {
        slot.memos[idx] = { value: factory(), deps };
      }
      return slot.memos[idx].value;
    },
    useCallback(fn, deps) {
      const slot = currentSlot;
      const idx = slot.cbIdx++;
      if (!slot.callbacks[idx] || !deps || deps.some((v, i) => !Object.is(v, slot.callbacks[idx].deps[i]))) {
        slot.callbacks[idx] = { fn, deps };
      }
      return slot.callbacks[idx].fn;
    },
    useEffect(callback, deps) {
      const slot = currentSlot;
      const idx = slot.effectIdx++;
      const prevDeps = slot.deps[idx];
      if (!prevDeps || !deps || deps.some((v, i) => !Object.is(v, prevDeps[i]))) {
        pendingEffects.push({ slot, idx, callback });
        slot.deps[idx] = deps;
      }
    },
  };

  function expand(node, path) {
    if (Array.isArray(node)) {
      return node.map((child, i) => expand(child, `${path}[${child?.key ?? i}]`));
    }
    if (!node || typeof node !== "object") return node;
    if (typeof node.type === "function") {
      const compPath = `${path}/${node.type.name || "Component"}${node.key != null ? `#${node.key}` : ""}`;
      const prevSlot = currentSlot;
      const slot = getInstance(compPath);
      slot.stateIdx = 0;
      slot.effectIdx = 0;
      slot.memoIdx = 0;
      slot.cbIdx = 0;
      currentSlot = slot;
      let rendered;
      try {
        rendered = node.type(node.props);
      } finally {
        currentSlot = prevSlot;
      }
      return expand(rendered, compPath);
    }
    if (node.props && "children" in node.props) {
      return {
        ...node,
        props: {
          ...node.props,
          children: expand(node.props.children, `${path}>${String(node.type)}`),
        },
      };
    }
    return node;
  }

  const mod = { exports: {} };
  new Function("require", "module", "exports", compiled.outputFiles[0].text)(
    (id) => (id === "react" ? hooks : require(id)),
    mod,
    mod.exports,
  );

  const recommendationSource = {
    scope: `${workspacePath ?? ""}:0`,
    revision: 1,
    status: "ready",
    refreshing: false,
    items: toReviewItems,
    response: { recommendations: toReviewItems, diagnostics: [] },
    refresh: async () => ({ recommendations: toReviewItems, diagnostics: [] }),
  };

  let currentProps = {
    recommendationSource,
    hasWorkspace: options.hasWorkspace ?? true,
    workspacePath,
    taskmasterReady: options.taskmasterReady ?? true,
    canFixWithAi: options.canFixWithAi ?? true,
    knownSessionIds: new Set(["sess-1", "sess-live"]),
    onSelectSession: (id) => calls.selectedSessions.push(id),
    onFixWithAi: (rec) => calls.fixed.push(rec),
    onDraftInNewSession: (rec) => calls.drafted.push(rec),
    onOpenSettings: () => { calls.settingsOpened++; },
    onOpenPrivacySettings: () => { calls.privacySettingsOpened++; },
    focusedRecommendationId: options.focusedRecommendationId ?? null,
    expandedRecommendationId: expandedId,
    onOpenRecommendation: (id) => {
      calls.openedRecommendations.push(id);
      expandedId = id;
      currentProps = { ...currentProps, expandedRecommendationId: expandedId };
    },
    onToggleRecommendation: (id) => {
      expandedId = expandedId === id ? null : id;
      currentProps = { ...currentProps, expandedRecommendationId: expandedId };
    },
    focusRecommendationId: options.focusRecommendationId ?? null,
    onRecommendationFocusHandled: () => {},
  };

  const render = (overrides) => {
    if (overrides) currentProps = { ...currentProps, ...overrides };
    return expand(React.createElement(mod.exports.default, currentProps), "root");
  };

  const settle = async (rounds = 4) => {
    for (let i = 0; i < rounds; i++) {
      render();
      while (pendingEffects.length) {
        const { slot, idx, callback } = pendingEffects.shift();
        if (typeof slot.cleanups[idx] === "function") slot.cleanups[idx]();
        slot.cleanups[idx] = callback();
      }
      await new Promise((resolve) => setImmediate(resolve));
    }
    return render();
  };

  const tree = await settle();
  const unmount = () => {
    for (const slot of instances.values()) {
      for (const cleanup of slot.cleanups) {
        if (typeof cleanup === "function") cleanup();
      }
      slot.cleanups.length = 0;
    }
  };
  return {
    tree,
    render,
    settle,
    unmount,
    calls,
    intervals,
    eventListeners,
    setBrainStatus(next) { brainStatus = next; },
    setToReview(next) { toReviewItems = next; },
    setInProgress(next) { inProgressItems = next; },
    setHistory(next) { historyItems = next; },
    async tickIntervals() {
      for (const entry of [...intervals.values()]) {
        entry.fn();
      }
      return settle();
    },
  };
}

test("simplified panel renders single Analyze repo button, Settings gear, and omits legacy multi-engine clutter", async (t) => {
  const view = await mountPanel(t);
  const tree = view.render();
  const all = nodes(tree);
  const fullText = text(tree);

  const analyzeBtn = all.find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(analyzeBtn, "expected single 'Analyze repo' primary button");
  assert.equal(Boolean(analyzeBtn.props.disabled), false);

  const settingsBtn = all.find(
    (n) => n.type === "button" && n.props["aria-label"] === "Recommendations settings",
  );
  assert.ok(settingsBtn, "expected Settings gear button labeled 'Recommendations settings'");
  settingsBtn.props.onClick();
  assert.equal(view.calls.settingsOpened, 1);

  for (const forbidden of [
    "Other assessment options",
    "Recommendation maintenance",
    "Check recommendation backlog",
    "Best next improvement",
    "Preferred next improvement",
    "Problem area",
    "Group by area",
    "Review workflow",
    "Check agent readiness",
    "Find next improvement",
    "Run discovery",
  ]) {
    assert.ok(!fullText.includes(forbidden), `legacy UI text must not appear: ${forbidden}`);
  }
  assert.equal(view.calls.legacyAdviceStatus, 0);
  assert.equal(view.calls.legacyReadinessStatus, 0);
});

test("Analyze repo starts a run, displays Analyzing + Cancel + activity line, and Cancel invokes cancelBrainAnalysis", async (t) => {
  let runState = null;
  const view = await mountPanel(t, {
    onRunBrainAnalysis: async () => {
      runState = {
        id: "brain-run-42",
        state: "running",
        isManual: true,
        provider: "codex",
        model: "gpt-5.4",
        reasoningEffort: "medium",
        startedAt: new Date(Date.now() - 5000).toISOString(),
        completedAt: null,
        error: null,
        snapshotId: null,
      };
      return { outcome: "started", runId: "brain-run-42", reason: null };
    },
    onGetBrainAnalysis: async (ws) => ({
      workspacePath: ws,
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: runState,
      latestSnapshot: makeSnapshot({ overallScore: 74, coverage: 14 }),
      previousSnapshot: null,
      snapshots: [makeSnapshot({ overallScore: 74, coverage: 14 })],
    }),
  });

  const analyzeBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(analyzeBtn);
  await analyzeBtn.props.onClick();
  await view.settle();

  assert.deepEqual(view.calls.runBrainAnalysis, ["/workspace"]);
  const runningTree = view.render();
  const runningText = text(runningTree);
  const runningButtons = nodes(runningTree).filter((n) => n.type === "button");

  const analyzingBtn = runningButtons.find((n) => text(n).trim() === "Analyzing…");
  assert.ok(analyzingBtn, "expected 'Analyzing…' button while run is active");
  assert.equal(analyzingBtn.props.disabled, true);

  const cancelBtn = runningButtons.find((n) => text(n).trim() === "Cancel");
  assert.ok(cancelBtn, "expected 'Cancel' button while run is active");

  assert.match(runningText, /74 \/ 100/);
  assert.match(runningText, /Inspecting repository with Codex…/);

  await cancelBtn.props.onClick();
  await view.settle();
  assert.deepEqual(view.calls.cancelBrainAnalysis, ["/workspace"]);
});

test("partial-coverage snapshot shows numeric score and coverage/14 areas — never 'Partial'", async (t) => {
  const partialSnapshot = makeSnapshot({
    id: "snap-partial",
    completedAt: "2026-12-06T08:01:00Z",
    coverage: 12,
    overallScore: 74,
    concepts: sampleConceptRatings({
      observability: { maturity: null, rationale: "No telemetry configured yet.", nextStep: "Add structured logs." },
      "durable-memory": { maturity: null, rationale: "No memory files found.", nextStep: "Document decisions." },
    }),
  });
  const olderSnapshot = makeSnapshot({
    id: "snap-older",
    completedAt: "2026-12-01T08:00:00Z",
    gitHead: "1122334455667788",
    coverage: 12,
    overallScore: 68,
    summary: "Earlier baseline snapshot.",
  });

  const view = await mountPanel(t, {
    brainStatus: {
      workspacePath: "/workspace",
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: null,
      latestSnapshot: partialSnapshot,
      previousSnapshot: olderSnapshot,
      snapshots: [olderSnapshot, partialSnapshot],
    },
  });

  const tree = view.render();
  const fullText = text(tree);
  assert.match(fullText, /74 \/ 100/);
  assert.match(fullText, /12\/14 areas/);
  assert.match(fullText, /\+6 since last run/);
  assert.doesNotMatch(fullText, /\bPartial\b/);

  // Expand Breakdown and verify all 14 concepts in rubric order
  const breakdownBtn = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "Breakdown");
  assert.ok(breakdownBtn, "expected Breakdown toggle button");
  breakdownBtn.props.onClick();
  const breakdownTree = view.render();
  const breakdownItems = nodes(breakdownTree).filter((n) => n.type === "li" && n.props.className === "brain-breakdown-item");
  assert.equal(breakdownItems.length, 14, "expected all 14 concepts in rubric order");
  assert.match(text(breakdownItems[0]), /Context discovery/);
  assert.match(text(breakdownItems[13]), /Human oversight/);
  const breakdownText = text(breakdownTree);
  assert.match(breakdownText, /Unassessed/);
  assert.match(breakdownText, /No telemetry configured yet\./);
  assert.match(breakdownText, /Add structured logs\./);

  // Expand History and switch to older snapshot
  const historyBtn = nodes(breakdownTree).find((n) => n.type === "button" && text(n).trim() === "History");
  assert.ok(historyBtn, "expected History toggle button on score card");
  historyBtn.props.onClick();
  const historyTree = view.render();
  const historyOptions = nodes(historyTree).filter(
    (n) => n.type === "button" && typeof n.props.className === "string" && n.props.className.includes("brain-history-option"),
  );
  assert.equal(historyOptions.length, 2);
  assert.match(text(historyOptions[0]), /74 \/ 100/);
  assert.match(text(historyOptions[1]), /68 \/ 100/);
  assert.match(text(historyOptions[1]), /1122334/);

  // Clicking older snapshot updates displayed score and summary
  historyOptions[1].props.onClick();
  const olderViewText = text(view.render());
  assert.match(olderViewText, /Earlier baseline snapshot\./);
  assert.match(olderViewText, /First assessment/);
});

test("zero-coverage or missing snapshot shows em-dash and failed run preserves saved score", async (t) => {
  const saved = makeSnapshot({ overallScore: 70, coverage: 14 });
  const failedView = await mountPanel(t, {
    brainStatus: {
      workspacePath: "/workspace",
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: {
        id: "brain-run-fail",
        state: "failed",
        isManual: true,
        provider: "codex",
        model: "gpt-5.4",
        reasoningEffort: "medium",
        startedAt: "2026-12-06T08:05:00Z",
        completedAt: "2026-12-06T08:06:00Z",
        error: "Codex CLI exited with status 1",
        snapshotId: null,
      },
      latestSnapshot: saved,
      previousSnapshot: null,
      snapshots: [saved],
    },
  });
  const failedText = text(failedView.render());
  assert.match(failedText, /70 \/ 100/, "last saved score must stay visible after a failed run");
  assert.match(failedText, /Codex CLI exited with status 1/);

  const zeroView = await mountPanel(t, {
    brainStatus: {
      workspacePath: "/workspace",
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: null,
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: null,
      latestSnapshot: makeSnapshot({ coverage: 0, overallScore: null }),
      previousSnapshot: null,
      snapshots: [makeSnapshot({ coverage: 0, overallScore: null })],
    },
  });
  const zeroText = text(zeroView.render());
  assert.match(zeroText, /—/);
  assert.match(zeroText, /0\/14 areas/);
  assert.doesNotMatch(zeroText, /\bPartial\b/);
});

test("unconfigured provider disables Analyze repo and links to Recommendations settings", async (t) => {
  const view = await mountPanel(t, {
    brainStatus: {
      workspacePath: "/workspace",
      configured: false,
      provider: null,
      model: null,
      reasoningEffort: null,
      backgroundEnabled: false,
      unavailableReason: "Brain analysis requires Codex or Claude Code",
      bundleVersion: "brain-5",
      run: null,
      latestSnapshot: null,
      previousSnapshot: null,
      snapshots: [],
    },
  });

  const tree = view.render();
  const all = nodes(tree);
  const fullText = text(tree);

  const analyzeBtn = all.find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(analyzeBtn);
  assert.equal(analyzeBtn.props.disabled, true);
  assert.match(fullText, /Brain analysis requires Codex or Claude Code/);

  const settingsLink = all.find(
    (n) => n.type === "button" && /Open Recommendations settings/i.test(text(n)),
  );
  assert.ok(settingsLink, "expected inline button to open Recommendations settings");
  settingsLink.props.onClick();
  assert.equal(view.calls.settingsOpened, 1);
});

test("tabs cleanly separate Analysis, Observations, and History while keeping in-progress cards in their origin tab", async (t) => {
  const brainProposed = makeBrainRecommendation();
  const brainAccepted = makeBrainRecommendation({
    id: "rec-brain-active",
    title: "Enforce type-check in pre-commit",
    status: "accepted",
    targetSessionId: "sess-live",
  });
  const obsProposed = makeObservationRecommendation();
  const historyCompleted = makeBrainRecommendation({
    id: "rec-hist-1",
    title: "Completed Brain improvement",
    status: "completed",
  });
  const historyDismissed = makeObservationRecommendation({
    id: "rec-hist-2",
    title: "Dismissed observation item",
    status: "dismissed",
  });

  const view = await mountPanel(t, {
    toReview: [brainProposed, obsProposed],
    inProgress: [brainAccepted],
    history: [historyCompleted, historyDismissed],
  });

  // Default tab is Analysis (2): includes proposed + accepted Brain cards, excludes Observation
  let tree = view.render();
  let fullText = text(tree);
  assert.match(fullText, /Analysis \(2\)/);
  assert.match(fullText, /Observations \(1\)/);
  assert.match(fullText, /History \(2\)/);
  assert.match(fullText, /Add deterministic verification script/);
  assert.match(fullText, /Enforce type-check in pre-commit/);
  assert.match(fullText, /Open handling session/);
  assert.ok(!fullText.includes("Document pnpm-only rule in AGENTS.md"));

  // Brain card shows target concepts and NO unverifiedAdviceWarning
  assert.match(fullText, /Improves:\s*Verification,\s*Change safety/i);
  assert.ok(!fullText.includes(unverifiedAdviceWarning), "brain:v2 cards must never show unverifiedAdviceWarning");

  // Direct Fix with AI button on proposed card without expanding
  const fixBtn = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "Fix with AI");
  assert.ok(fixBtn, "expected direct Fix with AI button on proposed card");
  fixBtn.props.onClick();
  assert.equal(view.calls.fixed.length, 1);
  assert.equal(view.calls.fixed[0].id, "rec-brain-1");

  // Expanding brain:v2 card shows proposedImprovement, verificationHint, evidencePaths, rationale
  const expandBtn = nodes(tree).find(
    (n) => n.type === "button" && n.props.className === "recommendation-expand",
  );
  assert.ok(expandBtn);
  expandBtn.props.onClick();
  const expandedText = text(view.render());
  assert.match(expandedText, /Create scripts\/verify-repo\.sh and document it in AGENTS\.md\./);
  assert.match(expandedText, /Run bash scripts\/verify-repo\.sh/);
  assert.match(expandedText, /scripts\/verify-repo\.sh/);
  assert.match(expandedText, /AGENTS\.md/);

  // Switch to Observations tab
  const obsTab = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "Observations (1)");
  assert.ok(obsTab);
  obsTab.props.onClick();
  tree = await view.settle();
  fullText = text(tree);
  assert.match(fullText, /Document pnpm-only rule in AGENTS\.md/);
  assert.match(fullText, /2 occurrences across 2 sessions/);
  assert.ok(!fullText.includes("Add deterministic verification script"));

  // Unified Fix with AI on Observation card too
  const obsFixBtn = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "Fix with AI");
  assert.ok(obsFixBtn);
  obsFixBtn.props.onClick();
  assert.equal(view.calls.fixed.length, 2);
  assert.equal(view.calls.fixed[1].id, "rec-obs-1");

  // Switch to History tab
  const histTab = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "History (2)");
  assert.ok(histTab);
  histTab.props.onClick();
  tree = await view.settle();
  fullText = text(tree);
  assert.match(fullText, /Completed Brain improvement/);
  assert.match(fullText, /Dismissed observation item/);
  assert.ok(!nodes(tree).some((n) => n.type === "button" && text(n).trim() === "Fix with AI"));
});

test("deep-link focus switches automatically to Observations or History when target lives there", async (t) => {
  const obs = makeObservationRecommendation({ id: "rec-obs-focus" });
  const hist = makeBrainRecommendation({ id: "rec-hist-focus", status: "completed", title: "Focused history item" });

  const obsView = await mountPanel(t, {
    toReview: [makeBrainRecommendation(), obs],
    focusedRecommendationId: "rec-obs-focus",
    focusRecommendationId: "rec-obs-focus",
  });
  const obsTree = obsView.render();
  const obsTab = nodes(obsTree).find((n) => n.type === "button" && n.props.role === "tab" && text(n).startsWith("Observations"));
  assert.equal(obsTab?.props["aria-selected"], true);
  assert.match(text(obsTree), /Document pnpm-only rule in AGENTS\.md/);

  const histView = await mountPanel(t, {
    toReview: [makeBrainRecommendation()],
    history: [hist],
    focusedRecommendationId: "rec-hist-focus",
    focusRecommendationId: "rec-hist-focus",
  });
  const histTree = histView.render();
  const histTab = nodes(histTree).find((n) => n.type === "button" && n.props.role === "tab" && text(n).startsWith("History"));
  assert.equal(histTab?.props["aria-selected"], true);
  assert.match(text(histTree), /Focused history item/);
});

test("Dismiss removes proposed card and refreshes; errors stay inline on the card", async (t) => {
  const okView = await mountPanel(t);
  const dismissBtn = nodes(okView.render()).find((n) => n.type === "button" && text(n).trim() === "Dismiss");
  assert.ok(dismissBtn);
  await dismissBtn.props.onClick();
  await okView.settle();
  assert.deepEqual(okView.calls.dismissed, ["rec-brain-1"]);
  assert.match(text(okView.render()), /Analysis \(0\)/);

  const errView = await mountPanel(t, { failDismiss: "Dismissal rejected" });
  const errDismiss = nodes(errView.render()).find((n) => n.type === "button" && text(n).trim() === "Dismiss");
  await errDismiss.props.onClick();
  await errView.settle();
  assert.match(text(errView.render()), /Dismissal rejected/);
});

test("workspace gating disables Analyze repo and avoids polling when workspace or backend is not ready", async (t) => {
  const noWs = await mountPanel(t, { hasWorkspace: false, workspacePath: null });
  const noWsTree = noWs.render();
  assert.equal(noWs.calls.getBrainAnalysis, 0);
  assert.equal(noWs.calls.inboxViews.length, 0);
  const noWsBtn = nodes(noWsTree).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.equal(noWsBtn?.props.disabled, true);
  assert.match(text(noWsTree), /Choose a workspace/);

  const notReady = await mountPanel(t, { hasWorkspace: true, taskmasterReady: false });
  assert.equal(notReady.calls.getBrainAnalysis, 0);
  const notReadyBtn = nodes(notReady.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.equal(notReadyBtn?.props.disabled, true);
});

test("brain:v2 recommendation uses unified editable Fix with AI prompt without Advice Protocol v3 warning", () => {
  const brainRec = makeBrainRecommendation();
  assert.equal(isUnverifiedAdvice(brainRec), false);
  const draft = buildFixPromptDraft(brainRec);
  assert.match(draft, /GET \/taskmaster\/recommendations\//);
  assert.doesNotMatch(draft, /Add a single repo-level verify script|Create scripts\/verify-repo\.sh/);
  assert.ok(!draft.includes(unverifiedAdviceWarning));
  assert.deepEqual(
    buildRecommendationAcceptOptions(brainRec, "sess-1", "User edited prompt"),
    { sessionId: "sess-1", prompt: "User edited prompt\r" },
  );
});

test("polling refreshes recommendations automatically when Brain run transitions from running to succeeded", async (t) => {
  let runState = "running";
  let snap = makeSnapshot({ id: "snap-1", overallScore: 60 });
  const view = await mountPanel(t, {
    onGetBrainAnalysis: async (ws) => ({
      workspacePath: ws,
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: {
        id: "brain-run-1",
        state: runState,
        isManual: true,
        provider: "codex",
        model: "gpt-5.4",
        reasoningEffort: "medium",
        startedAt: "2026-12-06T08:00:00Z",
        completedAt: runState === "succeeded" ? "2026-12-06T08:01:00Z" : null,
        error: null,
        snapshotId: runState === "succeeded" ? "snap-2" : null,
      },
      latestSnapshot: snap,
      previousSnapshot: null,
      snapshots: [snap],
    }),
  });

  const inboxReadsBefore = view.calls.inboxViews.length;
  runState = "succeeded";
  snap = makeSnapshot({ id: "snap-2", overallScore: 82 });
  view.setToReview([
    makeBrainRecommendation({ id: "rec-brain-new", title: "Brand new Brain recommendation" }),
  ]);

  await view.tickIntervals();
  const updatedText = text(view.render());
  assert.ok(view.calls.inboxViews.length > inboxReadsBefore, "expected recommendation refresh on run completion");
  assert.match(updatedText, /82 \/ 100/);
  assert.match(updatedText, /Brand new Brain recommendation/);
});

test("History tab shows loading state instead of flashing empty state while loading on first click", async (t) => {
  let releaseHistory = null;
  const hist1 = makeBrainRecommendation({ id: "rec-hist-1", title: "Completed item 1", status: "completed" });
  const hist2 = makeObservationRecommendation({ id: "rec-hist-2", title: "Dismissed item 2", status: "dismissed" });

  const view = await mountPanel(t, {
    history: [hist1, hist2],
    onGetInboxView: async (viewName) => {
      if (viewName === "history") {
        await new Promise((resolve) => {
          releaseHistory = resolve;
        });
      }
    },
  });

  const histTab = nodes(view.render()).find(
    (n) => n.type === "button" && n.props.role === "tab" && text(n).trim() === "History (2)",
  );
  assert.ok(histTab);
  histTab.props.onClick();
  await view.settle(2);

  assert.ok(typeof releaseHistory === "function", "expected history fetch to be in flight");
  const loadingText = text(view.render());
  assert.match(loadingText, /Loading recommendations…/);
  assert.doesNotMatch(loadingText, /No completed or dismissed recommendations yet\./);

  releaseHistory();
  await view.settle();
  const settledText = text(view.render());
  assert.doesNotMatch(settledText, /Loading recommendations…/);
  assert.match(settledText, /Completed item 1/);
  assert.match(settledText, /Dismissed item 2/);
});

test("deep-link focus to a terminal card loads the full History list and handles mounted-panel focus changes", async (t) => {
  const hist1 = makeBrainRecommendation({ id: "rec-hist-1", title: "Focused history item 1", status: "completed" });
  const hist2 = makeBrainRecommendation({ id: "rec-hist-2", title: "Sibling history item 2", status: "completed" });
  const hist3 = makeObservationRecommendation({ id: "rec-hist-3", title: "Sibling history item 3", status: "dismissed" });

  // (a) Initial mount with deep-link into History must load all 3 history cards, not just the 1 focused card
  const initialFocusView = await mountPanel(t, {
    toReview: [makeBrainRecommendation()],
    history: [hist1, hist2, hist3],
    focusedRecommendationId: "rec-hist-1",
    focusRecommendationId: "rec-hist-1",
  });
  const initialFocusText = text(initialFocusView.render());
  assert.match(initialFocusText, /Focused history item 1/);
  assert.match(initialFocusText, /Sibling history item 2/);
  assert.match(initialFocusText, /Sibling history item 3/);
  assert.ok(initialFocusView.calls.inboxViews.includes("history"), "programmatic switch to History must load full history inbox");

  // (b) Changing focusedRecommendationId while already mounted must fetch unloaded card and switch tabs
  const mountedView = await mountPanel(t, {
    toReview: [makeBrainRecommendation()],
    history: [hist1, hist2, hist3],
  });
  assert.equal(mountedView.calls.detailReads.length, 0);
  mountedView.render({
    focusedRecommendationId: "rec-hist-2",
    focusRecommendationId: "rec-hist-2",
  });
  await mountedView.settle();
  assert.ok(mountedView.calls.detailReads.includes("rec-hist-2"), "mounted panel must fetch unloaded focused recommendation");
  const afterFocusTree = mountedView.render();
  const histTab = nodes(afterFocusTree).find(
    (n) => n.type === "button" && n.props.role === "tab" && text(n).startsWith("History"),
  );
  assert.equal(histTab?.props["aria-selected"], true);
  const afterFocusText = text(afterFocusTree);
  assert.match(afterFocusText, /Sibling history item 2/);
  assert.match(afterFocusText, /Sibling history item 3/);
});

test("existing snapshot with empty summary never displays 'No repo analysis yet'", async (t) => {
  const emptySummarySnapshot = makeSnapshot({ overallScore: 74, coverage: 14, summary: "" });
  const view = await mountPanel(t, {
    brainStatus: {
      workspacePath: "/workspace",
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: null,
      latestSnapshot: emptySummarySnapshot,
      previousSnapshot: null,
      snapshots: [emptySummarySnapshot],
    },
  });

  const fullText = text(view.render());
  assert.match(fullText, /74 \/ 100/);
  assert.match(fullText, /14\/14 areas/);
  assert.doesNotMatch(fullText, /No repo analysis yet/);
});

test("cards mark aria-busy and disable Fix with AI and Dismiss during background refresh while keeping disclosure visible", async (t) => {
  let holdToReview = false;
  let releaseToReview = null;
  const view = await mountPanel(t, {
    toReview: [makeBrainRecommendation({ summary: "   " })],
    onGetInboxView: async (viewName) => {
      if (viewName === "to-review" && holdToReview) {
        holdToReview = false;
        await new Promise((resolve) => {
          releaseToReview = resolve;
        });
      }
    },
  });

  holdToReview = true;
  view.render({
    recommendationSource: {
      scope: "/workspace:0",
      revision: 2,
      status: "ready",
      refreshing: false,
      items: [],
      response: { recommendations: [], diagnostics: [] },
      refresh: async () => ({ recommendations: [], diagnostics: [] }),
    },
  });
  await view.settle(2);
  assert.ok(typeof releaseToReview === "function", "expected background refresh to be in flight");

  const refreshingTree = view.render();
  const card = nodes(refreshingTree).find((n) => n.type === "article" && n.props["data-recommendation-id"] === "rec-brain-1");
  assert.ok(card);
  assert.equal(card.props["aria-busy"], true, "card must set aria-busy during background refresh");
  assert.match(card.props.className, /recommendation-card--refreshing/);

  const fixBtn = nodes(card).find((n) => n.type === "button" && n.props.className === "recommendation-fix");
  const dismissBtn = nodes(card).find((n) => n.type === "button" && n.props.className === "recommendation-dismiss");
  const expandBtn = nodes(card).find((n) => n.type === "button" && n.props.className === "recommendation-expand");
  assert.equal(fixBtn?.props.disabled, true, "Fix with AI must be disabled during background refresh");
  assert.equal(dismissBtn?.props.disabled, true, "Dismiss must be disabled during background refresh");
  assert.equal(Boolean(expandBtn?.props.disabled), false, "Show details toggle stays enabled during refresh");
  assert.equal(expandBtn.props["aria-label"], "Show details");
  assert.equal(text(expandBtn), "Show details");
  assert.equal(
    text(nodes(card).find((n) => n.props?.className === "recommendation-summary")),
    "Consistent pre-commit checks across coding sessions.",
  );

  expandBtn.props.onClick();
  const expandedRefresh = nodes(view.render()).find((n) => n.type === "button" && n.props.className === "recommendation-expand");
  assert.equal(expandedRefresh.props["aria-label"], "Hide details");
  assert.equal(text(expandedRefresh), "Hide details");

  releaseToReview();
  await view.settle();
  const settledCard = nodes(view.render()).find((n) => n.type === "article" && n.props["data-recommendation-id"] === "rec-brain-1");
  assert.equal(settledCard?.props["aria-busy"], false);
  const settledExpand = nodes(settledCard).find((n) => n.type === "button" && n.props.className === "recommendation-expand");
  assert.equal(settledExpand.props["aria-label"], "Hide details for Add deterministic verification script");
  assert.equal(text(settledExpand), "Hide details");
  assert.doesNotMatch(text(settledCard), /Expected benefit/);
  settledExpand.props.onClick();
  const collapsedExpand = nodes(view.render()).find((n) => n.type === "button" && n.props.className === "recommendation-expand");
  assert.equal(collapsedExpand.props["aria-label"], "Show details for Add deterministic verification script");
  assert.equal(text(collapsedExpand), "Show details");

  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  assert.doesNotMatch(
    css,
    /\.recommendation-card--refreshing\s*>\s*:not\(\.recommendation-expand\)\s*\{\s*visibility:\s*hidden/,
    "CSS must not hide .recommendation-card-footer (which contains .recommendation-expand) during refresh",
  );
});

test("startingRun uses configured provider label instead of stale prior run and disables Cancel until active", async (t) => {
  let releaseStart = null;
  let runState = {
    id: "brain-run-prior",
    state: "failed",
    isManual: true,
    provider: "claude-code",
    model: "claude-sonnet-4-5",
    reasoningEffort: null,
    startedAt: "2026-12-06T07:00:00Z",
    completedAt: "2026-12-06T07:01:00Z",
    error: "Previous run failed",
    snapshotId: null,
  };

  const view = await mountPanel(t, {
    onRunBrainAnalysis: async () => {
      await new Promise((resolve) => {
        releaseStart = resolve;
      });
      runState = {
        id: "brain-run-next",
        state: "running",
        isManual: true,
        provider: "codex",
        model: "gpt-5.4",
        reasoningEffort: "medium",
        startedAt: new Date(Date.now() - 1000).toISOString(),
        completedAt: null,
        error: null,
        snapshotId: null,
      };
      return { outcome: "started", runId: "brain-run-next", reason: null };
    },
    onGetBrainAnalysis: async (ws) => ({
      workspacePath: ws,
      configured: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      backgroundEnabled: false,
      unavailableReason: null,
      bundleVersion: "brain-5",
      run: runState,
      latestSnapshot: makeSnapshot({ overallScore: 74, coverage: 14 }),
      previousSnapshot: null,
      snapshots: [makeSnapshot({ overallScore: 74, coverage: 14 })],
    }),
  });

  const analyzeBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(analyzeBtn);
  const startPromise = analyzeBtn.props.onClick();
  await view.settle(2);
  assert.ok(typeof releaseStart === "function", "expected runBrainAnalysis call to be in flight");

  const startingTree = view.render();
  const startingText = text(startingTree);
  assert.match(startingText, /Inspecting repository with Codex…/, "startingRun must show configured provider, not stale prior run provider");
  assert.doesNotMatch(startingText, /Inspecting repository with Claude Code…/);

  const startingCancelBtn = nodes(startingTree).find((n) => n.type === "button" && text(n).trim() === "Cancel");
  assert.ok(startingCancelBtn, "expected Cancel button while starting");
  assert.equal(startingCancelBtn.props.disabled, true, "Cancel must be disabled while startingRun is in flight");
  await startingCancelBtn.props.onClick();
  assert.deepEqual(view.calls.cancelBrainAnalysis, [], "clicking Cancel while startingRun must not call cancelBrainAnalysis");

  releaseStart();
  await startPromise;
  await view.settle();

  const activeCancelBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Cancel");
  assert.ok(activeCancelBtn);
  assert.equal(Boolean(activeCancelBtn.props.disabled), false, "Cancel must be enabled once run is actively running");
  await activeCancelBtn.props.onClick();
  await view.settle();
  assert.deepEqual(view.calls.cancelBrainAnalysis, ["/workspace"]);
});

test("App.css guards disabled header button hover and scopes recommendation-summary inside recommendation-card", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  assert.doesNotMatch(
    css,
    /\.recommendations-panel-header button:hover(?![:\w-])/,
    ".recommendations-panel-header button:hover must exclude :disabled buttons",
  );
  assert.match(
    css,
    /\.recommendations-panel-header button:hover:not\(:disabled\)/,
    "expected :not(:disabled) on .recommendations-panel-header button:hover",
  );
  assert.match(
    css,
    /\.recommendation-card\s+\.recommendation-summary\s*\{/,
    "expected .recommendation-card .recommendation-summary selector to outrank .recommendation-card p",
  );
});

test("reopening History after recommendations refresh on Analysis refetches fresh superseded records", async (t) => {
  const initialActive = makeBrainRecommendation({
    id: "rec-brain-old",
    title: "Old active brain card",
    status: "proposed",
  });
  const initialHistory = makeBrainRecommendation({
    id: "rec-hist-initial",
    title: "Earlier completed card",
    status: "completed",
  });
  const view = await mountPanel(t, {
    toReview: [initialActive],
    history: [initialHistory],
  });

  // 1. Open History once and verify initial history item is loaded.
  const historyTabBtn = () =>
    nodes(view.render()).find(
      (n) => n.type === "button" && n.props.role === "tab" && text(n).includes("History"),
    );
  const analysisTabBtn = () =>
    nodes(view.render()).find(
      (n) => n.type === "button" && n.props.role === "tab" && text(n).includes("Analysis"),
    );

  historyTabBtn().props.onClick();
  await view.settle();
  assert.equal(view.calls.inboxViews.filter((v) => v === "history").length, 1);
  assert.match(text(view.render()), /Earlier completed card/);

  // 2. Switch back to Analysis.
  analysisTabBtn().props.onClick();
  await view.settle();

  // 3. Simulate a Brain run / revision update superseding the old card while on Analysis.
  const replacementActive = makeBrainRecommendation({
    id: "rec-brain-new",
    title: "Fresh replacement brain card",
    status: "proposed",
  });
  const supersededCard = makeBrainRecommendation({
    id: "rec-brain-old",
    title: "Old active brain card",
    status: "superseded",
  });
  view.setToReview([replacementActive]);
  view.setHistory([supersededCard, initialHistory]);
  view.render({
    recommendationSource: {
      scope: "/workspace:0",
      revision: 2,
      status: "ready",
      refreshing: false,
      items: [replacementActive],
      response: { recommendations: [replacementActive], diagnostics: [] },
      refresh: async () => ({ recommendations: [replacementActive], diagnostics: [] }),
    },
  });
  await view.settle();

  // Should not have fetched history while still on Analysis, but History badge reflects new total.
  assert.equal(view.calls.inboxViews.filter((v) => v === "history").length, 1);
  assert.match(text(view.render()), /Fresh replacement brain card/);

  // 4. Reopen History: must invalidate prior cache and fetch the updated history list.
  historyTabBtn().props.onClick();
  await view.settle();
  assert.equal(
    view.calls.inboxViews.filter((v) => v === "history").length,
    2,
    "reopening History after a refresh on Analysis must re-fetch the history inbox",
  );
  const reopenedText = text(view.render());
  assert.match(reopenedText, /Old active brain card/, "newly superseded card must appear in History");
  assert.match(reopenedText, /Earlier completed card/);
});

test("saving recommendation settings refreshes Brain availability without remounting and enables Analyze repo", async (t) => {
  const unconfiguredStatus = {
    workspacePath: "/workspace",
    configured: false,
    provider: null,
    model: null,
    reasoningEffort: null,
    backgroundEnabled: false,
    unavailableReason: "Select Codex or Claude Code in Settings → Recommendations",
    bundleVersion: "brain-5",
    run: null,
    latestSnapshot: null,
    previousSnapshot: null,
    snapshots: [],
  };
  const configuredStatus = {
    workspacePath: "/workspace",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    bundleVersion: "brain-5",
    run: null,
    latestSnapshot: null,
    previousSnapshot: null,
    snapshots: [],
  };

  const view = await mountPanel(t, {
    brainStatus: unconfiguredStatus,
    toReview: [],
  });

  // Initially Analyze repo is disabled because no provider is configured.
  const initialAnalyzeBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(initialAnalyzeBtn, "expected Analyze repo button");
  assert.equal(initialAnalyzeBtn.props.disabled, true, "Analyze repo must start disabled when unconfigured");
  assert.equal(view.calls.getBrainAnalysis, 1);

  // User saves Codex in SettingsModal while RecommendationsPanel remains mounted behind it.
  view.setBrainStatus(configuredStatus);
  globalThis.window.dispatchEvent(new Event("orkworks:taskmaster-settings-saved"));
  await view.settle();

  assert.equal(
    view.calls.getBrainAnalysis,
    2,
    "dispatching orkworks:taskmaster-settings-saved must re-fetch getBrainAnalysis",
  );
  const refreshedAnalyzeBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(refreshedAnalyzeBtn, "expected Analyze repo button after refresh");
  assert.equal(
    Boolean(refreshedAnalyzeBtn.props.disabled),
    false,
    "Analyze repo must become enabled after recommendation settings are saved",
  );

  // Unmounting must clean up the window listener so later events do not trigger refreshes.
  view.unmount();
  globalThis.window.dispatchEvent(new Event("orkworks:taskmaster-settings-saved"));
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(
    view.calls.getBrainAnalysis,
    2,
    "unmounted RecommendationsPanel must not listen for orkworks:taskmaster-settings-saved",
  );
});

test("privacy-blocked Brain analysis renders a non-error status notice with settings link and refreshes on authority change", async (t) => {
  const blockedStatus = {
    workspacePath: "/workspace",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    privacyBlockedReason: "privacy_awaiting_acknowledgement",
    backgroundPrivacyBlockedReason: null,
    bundleVersion: "brain-5",
    run: null,
    latestSnapshot: null,
    previousSnapshot: null,
    snapshots: [],
  };
  const view = await mountPanel(t, {
    brainStatus: blockedStatus,
    toReview: [],
  });

  const tree = view.render();
  const analyzeBtn = nodes(tree).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.ok(analyzeBtn);
  assert.equal(analyzeBtn.props.disabled, true, "Analyze repo must be disabled while privacy authorization is pending");

  // Privacy block must be rendered as a non-error role="status" notice, never role="alert".
  const alerts = nodes(tree).filter((n) => n.props?.role === "alert");
  assert.equal(alerts.length, 0, "privacy-blocked status must not render an error alert");
  const statusNotices = nodes(tree).filter((n) => n.props?.role === "status").map(text).join(" ");
  assert.match(statusNotices, /authorization/i);
  assert.match(statusNotices, /Codex \/ gpt-5\.4/);

  const reviewBtn = nodes(tree).find((n) => n.type === "button" && /Review authorization/i.test(text(n)));
  assert.ok(reviewBtn, "expected Review authorization action button");
  reviewBtn.props.onClick();
  assert.equal(view.calls.privacySettingsOpened, 1);
  assert.equal(view.calls.settingsOpened, 0);

  // Approving authority dispatches orkworks:privacy-authority-changed and enables Analyze repo.
  view.setBrainStatus({
    ...blockedStatus,
    privacyBlockedReason: null,
  });
  globalThis.window.dispatchEvent(new Event("orkworks:privacy-authority-changed"));
  await view.settle();
  assert.equal(view.calls.getBrainAnalysis, 2);
  const enabledBtn = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Analyze repo");
  assert.equal(Boolean(enabledBtn.props.disabled), false);
});

test("post-send privacy-discarded Brain run renders a non-error status notice instead of failed error", async (t) => {
  const discardedStatus = {
    workspacePath: "/workspace",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    privacyBlockedReason: "privacy_revoked",
    backgroundPrivacyBlockedReason: null,
    bundleVersion: "brain-5",
    run: {
      id: "brain-run-discarded",
      state: "blocked",
      isManual: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      startedAt: "2026-12-07T10:00:00Z",
      completedAt: "2026-12-07T10:00:05Z",
      error: null,
      blockedReason: "privacy_discarded_after_send",
      snapshotId: null,
    },
    latestSnapshot: null,
    previousSnapshot: null,
    snapshots: [],
  };
  const view = await mountPanel(t, {
    brainStatus: discardedStatus,
    toReview: [],
  });
  const tree = view.render();
  const alerts = nodes(tree).filter((n) => n.props?.role === "alert");
  assert.equal(alerts.length, 0, "discarded-after-send run must not render as failed error alert");
  const statusNotices = nodes(tree).filter((n) => n.props?.role === "status").map(text).join(" ");
  assert.match(statusNotices, /discarded/i);
});

test("Breakdown next-step action runs focused Brain analysis, opens new recommendation, and shows no-op notice when resolved", async (t) => {
  const olderSnap = makeSnapshot({
    id: "snap-older",
    completedAt: "2026-12-01T08:01:00Z",
    overallScore: 70,
    concepts: sampleConceptRatings({
      "context-discovery": { maturity: 3, nextStep: "Link README Compose quick start to CI commands." },
      "progressive-disclosure": { maturity: 4, nextStep: null },
    }),
  });
  const latestSnap = makeSnapshot({
    id: "snap-latest",
    completedAt: "2026-12-06T08:01:00Z",
    overallScore: 95,
    concepts: sampleConceptRatings({
      "context-discovery": { maturity: 4, nextStep: "Link README Compose quick start to CI commands." },
      "progressive-disclosure": { maturity: 4, nextStep: null },
    }),
  });
  const baseStatus = {
    workspacePath: "/workspace",
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    reasoningEffort: "medium",
    backgroundEnabled: false,
    unavailableReason: null,
    bundleVersion: "brain-5",
    run: null,
    latestSnapshot: latestSnap,
    previousSnapshot: olderSnap,
    snapshots: [olderSnap, latestSnap],
  };
  let currentStatus = structuredClone(baseStatus);
  const focusedRec = makeBrainRecommendation({
    id: "rec-focused-compose",
    title: "Align README Compose quick start with CI",
    dedupeKey: "brain:v2:context-discovery:align-readme-compose",
    brainAnalysis: {
      snapshotId: "snap-older",
      gitHead: "abcdef1234567890",
      conceptIds: ["context-discovery"],
      verificationHint: "Run pnpm --dir docs docs:check",
    },
  });

  const view = await mountPanel(t, {
    brainStatus: currentStatus,
    toReview: [makeBrainRecommendation()],
    onGetBrainAnalysis: () => structuredClone(currentStatus),
    onFocusBrainAnalysis: (_ws, req) => {
      currentStatus = {
        ...currentStatus,
        run: {
          id: "brain-run-focused",
          state: "running",
          isManual: true,
          provider: "codex",
          model: "gpt-5.4",
          reasoningEffort: "medium",
          startedAt: "2026-12-07T10:00:00Z",
          completedAt: null,
          error: null,
          snapshotId: null,
          focusConceptId: req.conceptId,
          focusSnapshotId: req.snapshotId,
          outcomeNote: null,
          publishedRecommendationIds: [],
        },
      };
      return { outcome: "started", runId: "brain-run-focused", reason: null };
    },
  });

  // Switch to Observations tab first so we verify focused completion brings us back to Analysis.
  const obsTab = nodes(view.render()).find((n) => n.props?.role === "tab" && text(n).startsWith("Observations"));
  assert.ok(obsTab);
  obsTab.props.onClick();

  // Open Breakdown and History, then select the older snapshot.
  const breakdownToggle = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Breakdown");
  const historyToggle = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "History");
  breakdownToggle.props.onClick();
  historyToggle.props.onClick();

  const olderOption = nodes(view.render()).find(
    (n) => n.type === "button" && n.props?.className?.includes("brain-history-option") && text(n).includes("70 / 100"),
  );
  assert.ok(olderOption, "expected older snapshot in history");
  olderOption.props.onClick();

  const breakdownItems = nodes(view.render()).filter((n) => n.props?.className === "brain-breakdown-item");
  assert.equal(breakdownItems.length, 14);
  const contextItem = breakdownItems.find((n) => text(n).includes("Context discovery"));
  const disclosureItem = breakdownItems.find((n) => text(n).includes("Progressive disclosure"));
  assert.ok(contextItem && disclosureItem);

  const disclosureBtn = nodes(disclosureItem).find((n) => n.type === "button" && text(n).includes("Create recommendation"));
  assert.equal(disclosureBtn, undefined, "area without nextStep must not render a Create recommendation button");

  const createBtn = nodes(contextItem).find((n) => n.type === "button" && text(n).trim() === "Create recommendation");
  assert.ok(createBtn, "area with nextStep must render a Create recommendation button");
  assert.equal(createBtn.props["aria-label"], "Create recommendation for Context discovery");

  // Re-rendering with a fresh onOpenRecommendation callback must not re-fetch Brain status.
  const callsBeforeRerender = view.calls.getBrainAnalysis;
  view.render({ onOpenRecommendation: (id) => { view.calls.openedRecommendations.push(id); } });
  await view.settle();
  assert.equal(
    view.calls.getBrainAnalysis,
    callsBeforeRerender,
    "changing onOpenRecommendation identity must not restart Brain status fetches or polling",
  );

  // Trigger focused analysis on the selected historical snapshot.
  await createBtn.props.onClick();
  await view.settle();

  assert.deepEqual(view.calls.focusBrainAnalysis, [
    { workspacePath: "/workspace", snapshotId: "snap-older", conceptId: "context-discovery" },
  ]);
  const runningTree = view.render();
  const runningStatus = nodes(runningTree).filter((n) => n.props?.role === "status").map(text).join(" ");
  assert.match(runningStatus, /Context discovery/i);

  // Complete the focused run with a published recommendation ID.
  view.setToReview([makeBrainRecommendation(), focusedRec]);
  currentStatus = {
    ...currentStatus,
    run: {
      ...currentStatus.run,
      state: "succeeded",
      completedAt: "2026-12-07T10:00:12Z",
      outcomeNote: "README Compose instructions diverge from CI.",
      publishedRecommendationIds: [focusedRec.id],
    },
  };
  await view.tickIntervals();

  assert.deepEqual(view.calls.openedRecommendations, [focusedRec.id]);
  const analysisTab = nodes(view.render()).find((n) => n.props?.role === "tab" && text(n).startsWith("Analysis"));
  assert.equal(analysisTab.props["aria-selected"], true);

  // Now simulate a focused run that concludes with no recommendation (already addressed).
  currentStatus = {
    ...currentStatus,
    run: {
      id: "brain-run-focused-noop",
      state: "succeeded",
      isManual: true,
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "medium",
      startedAt: "2026-12-07T10:01:00Z",
      completedAt: "2026-12-07T10:01:05Z",
      error: null,
      snapshotId: null,
      focusConceptId: "context-discovery",
      focusSnapshotId: "snap-older",
      outcomeNote: "Already linked in README.md.",
      publishedRecommendationIds: [],
    },
  };
  view.setBrainStatus(currentStatus);
  globalThis.window.dispatchEvent(new Event("orkworks:taskmaster-settings-saved"));
  await view.settle();

  const noopTree = view.render();
  const noopNotice = nodes(noopTree).filter((n) => n.props?.role === "status").map(text).join(" ");
  assert.match(noopNotice, /Already linked in README\.md\./);
  assert.equal(nodes(noopTree).filter((n) => n.props?.role === "alert").length, 0);
});

test("Breakdown rows show read-only links to active Brain recommendations and jump to them in Analysis", async (t) => {
  const proposedRec = makeBrainRecommendation({
    id: "rec-verify-1",
    title: "Add deterministic verification script",
    status: "proposed",
    brainAnalysis: {
      snapshotId: "snap-latest",
      gitHead: "abcdef1234567890",
      conceptIds: ["verification", "change-safety"],
      verificationHint: "Run bash scripts/verify-repo.sh",
    },
  });
  const inProgressRec = makeBrainRecommendation({
    id: "rec-safety-2",
    title: "Enforce branch protection checks",
    status: "executing",
    dedupeKey: "brain:v2:change-safety:enforce-branch-protection",
    brainAnalysis: {
      snapshotId: "snap-older",
      gitHead: "abcdef1234567890",
      conceptIds: ["change-safety"],
      verificationHint: null,
    },
  });
  const historyRec = makeBrainRecommendation({
    id: "rec-done-observability",
    title: "Completed observability card",
    status: "completed",
    dedupeKey: "brain:v2:observability:completed",
    brainAnalysis: {
      snapshotId: "snap-latest",
      gitHead: "abcdef1234567890",
      conceptIds: ["observability"],
      verificationHint: null,
    },
  });

  const view = await mountPanel(t, {
    toReview: [proposedRec, makeObservationRecommendation()],
    inProgress: [inProgressRec],
    history: [historyRec],
  });

  // Switch to Observations tab first to confirm clicking a Breakdown link brings us back to Analysis.
  const obsTab = nodes(view.render()).find((n) => n.props?.role === "tab" && text(n).startsWith("Observations"));
  assert.ok(obsTab);
  obsTab.props.onClick();

  const breakdownToggle = nodes(view.render()).find((n) => n.type === "button" && text(n).trim() === "Breakdown");
  assert.ok(breakdownToggle);
  breakdownToggle.props.onClick();

  const items = nodes(view.render()).filter((n) => n.props?.className === "brain-breakdown-item");
  const verificationItem = items.find((n) => text(n).includes("Verification"));
  const safetyItem = items.find((n) => text(n).includes("Change safety"));
  const observabilityItem = items.find((n) => text(n).includes("Observability"));
  assert.ok(verificationItem && safetyItem && observabilityItem);

  const verificationLinks = nodes(verificationItem).filter(
    (n) => n.type === "button" && n.props?.className?.includes("brain-breakdown-rec-link"),
  );
  assert.equal(verificationLinks.length, 1);
  assert.match(text(verificationLinks[0]), /Add deterministic verification script/);
  assert.equal(
    verificationLinks[0].props["aria-label"],
    "Open recommendation: Add deterministic verification script",
  );

  // Create recommendation action still coexists alongside active links.
  assert.ok(
    nodes(verificationItem).find((n) => n.type === "button" && text(n).trim() === "Create recommendation"),
    "Create recommendation button must remain available alongside active recommendation links",
  );

  const safetyLinks = nodes(safetyItem).filter(
    (n) => n.type === "button" && n.props?.className?.includes("brain-breakdown-rec-link"),
  );
  assert.equal(safetyLinks.length, 2, "multi-concept and in-progress cards should both appear under Change safety");
  const inProgressLink = safetyLinks.find((n) => text(n).includes("Enforce branch protection checks"));
  assert.ok(inProgressLink);
  assert.match(text(inProgressLink), /In progress/);
  assert.equal(
    inProgressLink.props["aria-label"],
    "Open recommendation: Enforce branch protection checks (in progress)",
  );

  const observabilityLinks = nodes(observabilityItem).filter(
    (n) => n.type === "button" && n.props?.className?.includes("brain-breakdown-rec-link"),
  );
  assert.equal(observabilityLinks.length, 0, "terminal history cards must not appear as active Breakdown links");

  // Clicking a linked recommendation opens it in Analysis without triggering inference.
  inProgressLink.props.onClick();
  await view.settle();

  assert.deepEqual(view.calls.openedRecommendations, ["rec-safety-2"]);
  assert.equal(view.calls.runBrainAnalysis.length, 0);
  assert.equal(view.calls.focusBrainAnalysis.length, 0);
  const analysisTab = nodes(view.render()).find((n) => n.props?.role === "tab" && text(n).startsWith("Analysis"));
  assert.equal(analysisTab.props["aria-selected"], true);

  // When the recommendation list errors, Breakdown omits links rather than showing stale badges.
  const errored = await mountPanel(t, {
    toReview: [proposedRec],
    onGetInboxView: () => { throw new Error("Inbox unavailable"); },
  });
  const erroredToggle = nodes(errored.render()).find((n) => n.type === "button" && text(n).trim() === "Breakdown");
  erroredToggle.props.onClick();
  const erroredLinks = nodes(errored.render()).filter(
    (n) => n.type === "button" && n.props?.className?.includes("brain-breakdown-rec-link"),
  );
  assert.equal(erroredLinks.length, 0, "Breakdown must not render recommendation links when inbox load failed");
});

test("Draft in New session… renders on eligible ordinary proposals even when Fix with AI is disabled, and is omitted for packet-backed, approval-gated, or assessment-backed proposals", async (t) => {
  const ordinary = makeBrainRecommendation({
    id: "rec-ordinary",
    title: "Ordinary unbound proposal",
    requiresApproval: false,
    assessment: undefined,
  });
  const approvalGated = makeBrainRecommendation({
    id: "rec-approval",
    title: "Approval-gated proposal",
    requiresApproval: true,
  });
  const packetBacked = makeBrainRecommendation({
    id: "rec-packet",
    title: "Packet-backed proposal",
    requiresApproval: false,
    completionPacket: {
      schemaVersion: 1,
      evidenceVersion: 1,
      packetId: "pkt-1",
      sourceSessionId: "sess-1",
      observedAt: "2026-12-17T10:00:00Z",
      provenance: { sourceSessionId: "sess-1", workspaceId: "/workspace", workspaceSnapshotId: "snap-1", observedAt: "2026-12-17T10:00:00Z" },
      subject: { workspaceId: "/workspace", scope: "test", snapshotId: "snap-1", attribution: "unambiguous", changedPaths: ["a.ts"] },
      verification: null,
      review: null,
      missingEvidence: [],
      conflictingEvidence: [],
      action: { prompt: "Apply packet", model: null, scope: "test", role: "fix" },
      readiness: "findings_need_fix",
      revision: 1,
      evidenceFingerprint: "a".repeat(64),
      approval: null,
      supersedesPacketId: null,
      lineage: [],
      completionIdempotencyKey: null,
    },
  });

  const view = await mountPanel(t, {
    toReview: [ordinary, approvalGated, packetBacked],
    canFixWithAi: false,
  });

  const tree = view.render();
  const cards = nodes(tree).filter((n) => n.type === "article" && n.props?.["data-recommendation-id"]);
  const ordinaryCard = cards.find((n) => n.props["data-recommendation-id"] === "rec-ordinary");
  const approvalCard = cards.find((n) => n.props["data-recommendation-id"] === "rec-approval");
  const packetCard = cards.find((n) => n.props["data-recommendation-id"] === "rec-packet");
  assert.ok(ordinaryCard && approvalCard && packetCard);

  const ordinaryFix = nodes(ordinaryCard).find((n) => n.type === "button" && n.props?.className === "recommendation-fix");
  const ordinaryDraft = nodes(ordinaryCard).find((n) => n.type === "button" && n.props?.className === "recommendation-draft-session");
  assert.equal(ordinaryFix?.props.disabled, true);
  assert.ok(ordinaryDraft, "ordinary unbound recommendation must render Draft in New session…");
  assert.equal(text(ordinaryDraft).trim(), "Draft in New session…");
  assert.equal(ordinaryDraft.props.disabled, false);

  const approvalDraft = nodes(approvalCard).find((n) => n.type === "button" && n.props?.className === "recommendation-draft-session");
  assert.equal(approvalDraft, undefined, "requiresApproval recommendation must not render Draft in New session…");

  const packetDraft = nodes(packetCard).find((n) => n.type === "button" && n.props?.className === "recommendation-draft-session");
  assert.equal(packetDraft, undefined, "packet-backed recommendation must not render Draft in New session…");

  ordinaryDraft.props.onClick();
  assert.deepEqual(view.calls.drafted.map((r) => r.id), ["rec-ordinary"]);
  assert.equal(view.calls.fixed.length, 0);
});
