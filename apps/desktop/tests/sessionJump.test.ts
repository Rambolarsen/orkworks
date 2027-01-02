import test from "node:test";
import assert from "node:assert/strict";
import {
  emptyJumpMessage,
  filterSessionsForList,
  jumpCandidates,
  jumpSearchTerms,
  jumpMatchRanges,
  openAllSessionsActionLabel,
  sessionJumpScopeCopy,
  sessionJumpStatusMetadata,
  orderedAllLoadedSessions,
  rememberJumpSelection,
  SESSION_LIST_FILTER_LABELS,
} from "../src/sessionJump.ts";
import { buildActionsOverview } from "../src/actionsOverview.ts";
import type { SessionInfo } from "../src/api.ts";

const sessions = [
  { id: "a", label: "Alpha", lifecycle: "alive", sessionState: "active", branch: "feature/first", managedWorktree: { root: "/src/first-tree" } },
  { id: "b", label: "Beta", lifecycle: "dead", sessionState: "closed", branch: "fix/second", worktreeBinding: { root: "/src/second-tree" } },
  { id: "c", label: "Archived", lifecycle: "dead", sessionState: "archived" },
] as never;

test("picker candidates come only from the currently filtered Sessions list", () => {
  assert.deepEqual(filterSessionsForList(sessions, "all").map(s => s.id), ["a", "b"]);
  assert.deepEqual(filterSessionsForList(sessions, "closed").map(s => s.id), ["b"]);
  assert.deepEqual(filterSessionsForList(sessions, "archived").map(s => s.id), ["c"]);
  assert.deepEqual(jumpCandidates(filterSessionsForList(sessions, "closed"), "Alpha", []).map(s => s.id), []);
});

test("recent order is pruned to current candidates and query matches title branch and worktree name", () => {
  const visible = filterSessionsForList(sessions, "all");
  const recent = rememberJumpSelection(["missing", "a"], "b", visible);
  assert.deepEqual(recent, ["b", "a"]);
  assert.deepEqual(jumpCandidates(visible, "", recent).map(s => s.id), ["b", "a"]);
  assert.deepEqual(jumpCandidates(visible, "FIRST-TREE", recent).map(s => s.id), ["a"]);
  assert.deepEqual(jumpCandidates(visible, "fix/second", recent).map(s => s.id), ["b"]);
});


test("all query terms must match the same session across any searchable fields", () => {
  const visible = filterSessionsForList(sessions, "all");
  const ids = (query: string) => jumpCandidates(visible, query, ["b", "a"]).map(session => session.id);
  assert.deepEqual(ids("  TREE\t  FIX/SECOND\nbeT  "), ["b"]);
  assert.deepEqual(ids("alpha second-tree"), []);
  assert.deepEqual(ids("alpha missing"), []);
  assert.deepEqual(ids(" \t "), ["b", "a"]);
});

test("Jump highlights literal query words, preserving case and merging overlapping matches", () => {
  const matches = (value: string, query: string) => jumpMatchRanges(value, jumpSearchTerms(query))
    .map(({ start, end }) => value.slice(start, end));
  assert.deepEqual(matches("Fix [a]+.ts and FIX [a]+", "  FiX\t[a]+  fix "), ["Fix", "[a]+", "FIX", "[a]+"]);
  assert.deepEqual(matches("banana", "ana nan"), ["anana"]);
  assert.deepEqual(matches("release", "  "), []);
  assert.deepEqual(matches("İstanbul · File", "file"), ["File"]);
});

test("worktree name search accepts Windows paths", () => {
  const windows = [{ id: "win", label: "Windows session", worktreeBinding: { root: "C:\\work\\WinTree" } }] as never;
  assert.deepEqual(jumpCandidates(windows, "wintree", []).map(s => s.id), ["win"]);
});


test("Needs attention filters canonical live Actions obligations without changing order", () => {
  const row = (id: string, fields: Partial<SessionInfo> = {}): SessionInfo => ({
    id, label: id, status: "running", lifecycle: "alive", sessionState: "active",
    cwd: "/repo", created_at: "2026-12-11T00:00:00Z", ...fields,
  });
  const mixed = [
    row("failed", { attention: "failed" }),
    row("idle", { attention: "idle" }),
    row("blocked", { attention: "blocked" }),
    row("archived", { attention: "needs_you", sessionState: "archived" }),
    row("closed", { attention: "needs_you", lifecycle: "dead", sessionState: "closed", terminalOutcome: "error" }),
    row("question", { attention: "needs_you", attentionReason: "question" }),
    row("legacy", { attention: "waiting_for_input" as SessionInfo["attention"] }),
    row("creating", { attention: "blocked", lifecycle: "creating" }),
    row("stopping", { attention: "needs_you", lifecycle: "stopping" }),
    row("working", { attention: "working" }),
    row("capped", { attention: "capped" }),
    row("unknown"),
  ];
  const filtered = filterSessionsForList(mixed, "attention");
  assert.deepEqual(filtered.map(s => s.id), ["failed", "blocked", "question", "legacy"]);
  const actions = buildActionsOverview(mixed, "ready", [], "ready");
  assert.equal(filtered.length, actions.sessionCount);
  assert.deepEqual(jumpCandidates(filtered, "working", []).map(s => s.id), []);
  assert.deepEqual(jumpCandidates(filtered, "", ["question", "idle"]).map(s => s.id), ["question", "failed", "blocked", "legacy"]);
  assert.deepEqual(filterSessionsForList([], "attention"), []);
});

test("Dirty worktrees filter isolates retained_dirty and removal_failed managed worktrees across session states", () => {
  const row = (id: string, fields: Partial<SessionInfo> = {}): SessionInfo => ({
    id, label: id, status: "running", lifecycle: "alive", sessionState: "active",
    cwd: "/repo", created_at: "2026-12-11T00:00:00Z", ...fields,
  });
  const baseWorktree = { root: "/wt", branch: "feat", baseBranch: "main", workspaceId: "ws" };
  const mixed = [
    row("plain"),
    row("active-wt", { managedWorktree: { ...baseWorktree, cleanupStatus: "active" } }),
    row("removed-wt", { sessionState: "archived", managedWorktree: { ...baseWorktree, cleanupStatus: "removed" } }),
    row("dirty-closed", { sessionState: "closed", lifecycle: "dead", managedWorktree: { ...baseWorktree, cleanupStatus: "retained_dirty" } }),
    row("failed-archived", { sessionState: "archived", lifecycle: "dead", managedWorktree: { ...baseWorktree, cleanupStatus: "removal_failed" } }),
  ];
  assert.equal(SESSION_LIST_FILTER_LABELS.dirty_worktrees, "Dirty worktrees");
  assert.deepEqual(filterSessionsForList(mixed, "dirty_worktrees").map(s => s.id), ["dirty-closed", "failed-archived"]);
});

test("orderedAllLoadedSessions includes active, closed, and archived sessions without sidebar filter lock", () => {
  const ordered = orderedAllLoadedSessions(sessions);
  assert.deepEqual(new Set(ordered.map(s => s.id)), new Set(["a", "b", "c"]));
  assert.equal(ordered.length, 3);
});

test("jumpCandidates matches coding tool display name, attention, lifecycle, and dirty-worktree status without inventing missing fields", () => {
  const harnesses = [
    { id: "claude", name: "Claude Code" },
    { id: "codex", name: "Codex" },
  ];
  const row = (id: string, fields: Partial<SessionInfo> = {}): SessionInfo => ({
    id, label: id, status: "running", lifecycle: "alive", sessionState: "active",
    cwd: "/repo", created_at: "2026-12-11T00:00:00Z", ...fields,
  });
  const baseWorktree = { root: "/wt", branch: "feat", baseBranch: "main", workspaceId: "ws" };
  const mixed = [
    row("waiting-claude", { harness: "claude", attention: "needs_you", attentionReason: "approval" }),
    row("dirty-codex", {
      harness: "codex",
      lifecycle: "dead",
      sessionState: "closed",
      terminalOutcome: "neutral",
      managedWorktree: { ...baseWorktree, cleanupStatus: "retained_dirty" },
    }),
    row("archived-failed", {
      harness: "codex",
      lifecycle: "dead",
      sessionState: "archived",
      terminalOutcome: "error",
      managedWorktree: { ...baseWorktree, cleanupStatus: "removal_failed" },
    }),
    { id: "bare", label: "Bare session", cwd: "/repo", created_at: "2026-12-11T00:00:00Z" } as SessionInfo,
  ];

  const ids = (q: string) => jumpCandidates(mixed, q, [], harnesses).map(s => s.id);
  assert.deepEqual(ids("claude code"), ["waiting-claude"]);
  assert.deepEqual(ids("approval"), ["waiting-claude"]);
  assert.deepEqual(ids("codex dirty"), ["dirty-codex"]);
  assert.deepEqual(ids("closed"), ["dirty-codex"]);
  assert.deepEqual(ids("archived"), ["archived-failed"]);
  assert.deepEqual(ids("cleanup failed"), ["archived-failed"]);
  assert.deepEqual(ids("unknown"), []);
});

test("picker colors follow terminal outcome independently of archive and tool display name", () => {
  const row = sessionJumpStatusMetadata(
    { ...((sessions as SessionInfo[])[2]), harnessId: "codex", terminalOutcome: "killed" },
    [{ id: "codex", name: "Custom name" }],
  );
  assert.equal(row.toolId, "codex");
  assert.equal(row.codingTool, "Custom name");
  assert.equal(row.lifecycleBadge, "Archived");
  assert.equal(row.rawStatus, "killed");
});

test("Jump scope and empty copy distinguish SQLite running-only lists from full JSON workspace lists", () => {
  assert.deepEqual(sessionJumpScopeCopy(false, ""), {
    heading: "All loaded sessions",
    description: "All workspace states (active, closed, archived).",
  });
  assert.deepEqual(sessionJumpScopeCopy(false, "The session list is incomplete."), {
    heading: "All loaded sessions",
    description: "All workspace states (active, closed, archived). The session list is incomplete.",
  });
  assert.deepEqual(sessionJumpScopeCopy(true, ""), {
    heading: "Running sessions",
    description: "Running sessions (and any open past session). Use All sessions to browse or search history.",
  });
  assert.deepEqual(sessionJumpScopeCopy(true, "Session list is loading; showing loaded sessions."), {
    heading: "Running sessions",
    description: "Running sessions (and any open past session). Use All sessions to browse or search history. Session list is loading; showing loaded sessions.",
  });

  assert.equal(emptyJumpMessage("ready", 0, false), "No sessions in this workspace.");
  assert.equal(emptyJumpMessage("ready", 2, false), "No matching sessions in this workspace. Try another search.");
  assert.equal(
    emptyJumpMessage("ready", 0, true),
    "No running sessions in this workspace. Open All sessions to browse history.",
  );
  assert.equal(
    emptyJumpMessage("ready", 2, true),
    "No matching running sessions. Try another search or open All sessions for history.",
  );
  assert.equal(emptyJumpMessage("loading", 0, true), "Session list is loading.");
  assert.equal(emptyJumpMessage("unavailable", 0, true), "Session list is unavailable.");
  assert.equal(emptyJumpMessage("partial", 0, true), "No matching loaded sessions in this workspace.");

  assert.equal(openAllSessionsActionLabel(""), "Open All sessions");
  assert.equal(openAllSessionsActionLabel("  \t "), "Open All sessions");
  assert.equal(openAllSessionsActionLabel("Needle task"), "Search in All sessions");
  assert.equal(openAllSessionsActionLabel("  needle  "), "Search in All sessions");
});
