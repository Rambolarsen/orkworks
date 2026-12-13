import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

const require = createRequire(import.meta.url);
const compiled = await build({
  entryPoints: [fileURLToPath(new URL("../src/components/SessionListPanel.tsx", import.meta.url))],
  bundle: true, write: false, platform: "node", format: "cjs", packages: "external",
});
const component = { exports: {} };
new Function("require", "module", "exports", compiled.outputFiles[0].text)(require, component, component.exports);

function renderRow(overrides = {}, { unread = true, acknowledged = false } = {}) {
  const session = {
    id: "row", label: "Session", status: "ended", lifecycle: "dead",
    terminalOutcome: "error", memoryState: "remembered", resumeStrategy: "none",
    cwd: "/repo", created_at: "2026-11-06T10:00:00Z", ...overrides,
  };
  const html = renderToStaticMarkup(createElement(component.exports.default, {
    workspace: { path: "/repo" }, sessions: [session], activeSessionId: null,
    unreadIds: new Set(unread ? [session.id] : []),
    acknowledgedIds: new Set(acknowledged ? [session.id] : []), harnesses: [],
    onSelectSession() {}, onFocusTerminal() {}, onOpenWorkspace() {},
  }));
  const row = html.match(/<li class="([^"]*)" data-session-id="row"[^>]*>(.*?)<\/li>/s);
  assert.ok(row, "the real Sessions panel must render the fixture row");
  return { classes: row[1].split(" "), html: row[0], panelHtml: html };
}

test("dead error rows stay remembered without loud or unread treatment and retain the failed icon", () => {
  const { classes, html } = renderRow();
  assert.ok(classes.includes("session-row--remembered"));
  assert.ok(!classes.includes("session-row--loud"));
  assert.ok(!classes.includes("session-row--unread"));
  assert.match(html, /class="status-indicator" data-attention="failed" role="img" aria-label="Error"/);
  assert.doesNotMatch(html, /class="session-row-attention"|status-indicator-unread/);
});

test("live failed rows remain loud and unread when unacknowledged", () => {
  const { classes, html } = renderRow({ lifecycle: "alive", status: "running", attention: "failed", memoryState: "live", terminalOutcome: undefined });
  assert.ok(!classes.includes("session-row--remembered"));
  assert.ok(classes.includes("session-row--loud"));
  assert.ok(classes.includes("session-row--unread"));
  assert.match(html, /status-indicator-unread/);
  assert.match(html, /class="session-row-attention" data-attention="failed">Failed/);
});

test("acknowledging a live failed row suppresses loud treatment independently of unread", () => {
  const { classes, html } = renderRow({ lifecycle: "alive", status: "running", attention: "failed", memoryState: "live", terminalOutcome: undefined }, { acknowledged: true, unread: true });
  assert.ok(!classes.includes("session-row--remembered"));
  assert.ok(!classes.includes("session-row--loud"));
  assert.ok(classes.includes("session-row--unread"));
  assert.match(html, /class="session-row-attention" data-attention="failed">Failed/);
  assert.match(html, /status-indicator-unread/);
});

test("a read live failed row keeps loud treatment and its failed status icon", () => {
  const { classes, html } = renderRow({ lifecycle: "alive", status: "running", attention: "failed", memoryState: "live", terminalOutcome: undefined }, { unread: false });
  assert.ok(classes.includes("session-row--loud"));
  assert.ok(!classes.includes("session-row--unread"));
  assert.match(html, /class="status-indicator" data-attention="failed" role="img" aria-label="Failed"/);
});

test("areSessionListRowPropsEqual ignores enrichment-only churn and detects rendered field changes", () => {
  const areEqual = component.exports.areSessionListRowPropsEqual;
  assert.equal(typeof areEqual, "function", "SessionListPanel must export areSessionListRowPropsEqual");
  const baseSession = {
    id: "row-1",
    label: "Build API",
    status: "running",
    lifecycle: "alive",
    attention: "working",
    needsUserInput: false,
    terminalOutcome: undefined,
    usageLimitReached: false,
    usageLimitInherited: false,
    capacityCheckPending: false,
    memoryState: "live",
    resumeStrategy: "none",
    harnessId: "codex",
    harness: "Codex",
    cwd: "/repo",
    branch: "main",
    dirty: false,
    created_at: "2026-11-28T10:00:00Z",
    enrichmentRevision: "rev-1",
    enrichment: { state: "ready", checkedAt: 1000 },
  };
  const harnesses = [];
  const itemRefs = new Map();
  const onSelect = () => {};
  const onOpenMenu = () => {};
  const baseProps = {
    session: baseSession,
    selected: false,
    isUnread: false,
    acknowledged: false,
    pendingAction: undefined,
    resuming: false,
    menuOpen: false,
    harnesses,
    activityTime: "2m",
    activityTimestamp: "2026-11-28T10:00:00Z",
    archiveCountdown: null,
    itemRefs,
    onSelect,
    onOpenMenu,
  };

  // Non-location enrichment / stale / Git counts / summary-only updates must NOT trigger a row re-render.
  assert.equal(
    areEqual(baseProps, {
      ...baseProps,
      session: {
        ...baseSession,
        dirty: true,
        changedFiles: 5,
        summary: "Updated summary",
        enrichmentRevision: "rev-2",
        enrichment: { state: "stale", checkedAt: 6000 },
      },
    }),
    true,
    "enrichment-only session changes must not re-render SessionListRow",
  );

  // Every rendered session field change MUST trigger a row re-render.
  for (const [field, value] of [
    ["label", "Renamed"],
    ["branch", "feature"],
    ["worktreeBinding", { root: "/repo/task-tree", commonDir: "/repo/.git" }],
    ["lifecycle", "dead"],
    ["sessionState", "archived"],
    ["favorited", true],
    ["terminalOutcome", "error"],
    ["attention", "needs_you"],
    ["attentionReason", "approval"],
    ["usageLimitInherited", true],
    ["capacityCheckPending", true],
    ["harnessId", "claude"],
    ["harness", "Claude"],
  ]) {
    assert.equal(
      areEqual(baseProps, { ...baseProps, session: { ...baseSession, [field]: value } }),
      false,
      `changing rendered session field ${field} must re-render SessionListRow`,
    );
  }

  const bound = { ...baseProps, session: { ...baseSession, worktreeBinding: { root: "/parent-a/task-tree", commonDir: "/repo/.git" } } };
  assert.equal(areEqual(bound, { ...bound, session: { ...bound.session, worktreeBinding: { root: "/parent-b/task-tree", commonDir: "/other/.git" } } }), true,
    "different full roots with identical displayed folder names do not re-render the row");
  assert.equal(areEqual(bound, { ...bound, session: { ...bound.session, worktreeBinding: { root: "/parent-b/other-tree", commonDir: "/other/.git" } } }), false,
    "changed displayed worktree name re-renders the row");

  // Non-session row props must trigger a re-render.
  for (const [prop, value] of [
    ["selected", true],
    ["isUnread", true],
    ["acknowledged", true],
    ["pendingAction", "archive"],
    ["resuming", true],
    ["menuOpen", true],
    ["activityTime", "3m"],
    ["activityTimestamp", "2026-11-28T10:00:01Z"],
    ["archiveCountdown", "6h"],
    ["harnesses", [{ id: "codex", name: "Codex" }]],
  ]) {
    assert.equal(
      areEqual(baseProps, { ...baseProps, [prop]: value }),
      false,
      `changing prop ${prop} must re-render SessionListRow`,
    );
  }
});

test("live Needs You rows display compact verified wait reasons and keep generic wording otherwise", () => {
  const approval = renderRow({
    lifecycle: "alive", status: "running", attention: "needs_you", attentionReason: "approval",
    memoryState: "live", terminalOutcome: undefined,
  });
  assert.match(approval.html, /class="session-row-attention" data-attention="needs-you" title="Needs you — awaiting approval">Needs approval/);
  assert.match(approval.html, /aria-label="Unread: Needs you — approval"/);

  const question = renderRow({
    lifecycle: "alive", status: "running", attention: "needs_you", attentionReason: "question",
    memoryState: "live", terminalOutcome: undefined,
  }, { unread: false });
  assert.match(question.html, /class="session-row-attention" data-attention="needs-you" title="Needs you — awaiting answer">Question/);
  assert.match(question.html, /aria-label="Needs you — question"/);

  const generic = renderRow({
    lifecycle: "alive", status: "running", attention: "needs_you",
    memoryState: "live", terminalOutcome: undefined,
  }, { unread: false });
  assert.match(generic.html, /class="session-row-attention" data-attention="needs-you">Needs you/);
  assert.match(generic.html, /aria-label="Needs you"/);

  const historical = renderRow({
    lifecycle: "dead", status: "ended", attention: "needs_you", attentionReason: "approval",
    memoryState: "remembered", terminalOutcome: "ended",
  });
  assert.doesNotMatch(historical.html, /Needs approval/);
});


test("recorded Git context enriches an existing title tooltip and accessible description without exposing full paths", () => {
  const { html } = renderRow({
    branch: "feature/another-task",
    worktreeBinding: { root: "/parent/task-tree", commonDir: "/repo/.git" },
    managedWorktree: { root: "/another/task-tree", branch: "feature/another-task", cleanupStatus: "removed" },
  });
  assert.match(html, /aria-description="Recorded branch: feature\/another-task; Recorded worktree: task-tree"/);
  assert.match(html, /class="session-row-label" title="Session[\s\S]*Recorded branch: feature\/another-task; Recorded worktree: task-tree">Session<\/span>/);
  assert.doesNotMatch(html, /\/parent\/|\/another\/task-tree|\/repo\/\.git/);
  const noLocation = renderRow().html;
  assert.match(noLocation, /class="session-row-label" title="Session">Session<\/span>/);
  assert.doesNotMatch(noLocation, /aria-description=/);
});

test("group title exposes a semantic heading and explicitly shown row count", () => {
  const { panelHtml } = renderRow({ lifecycle: "alive", status: "running", attention: "working", terminalOutcome: undefined });
  assert.match(panelHtml, /<li class="session-group-header"><h3[^>]+aria-label="Active: 1 session shown"/);
  assert.doesNotMatch(panelHtml, /session-group-header"[^>]*role="presentation"/, "a presentational li would leave the heading as an invalid direct child of role=list");
  assert.match(panelHtml, /class="session-group-count">1 shown<\/span>/);
});
