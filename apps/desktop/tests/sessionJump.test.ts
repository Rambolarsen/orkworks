import test from "node:test";
import assert from "node:assert/strict";
import { filterSessionsForList, jumpCandidates, rememberJumpSelection } from "../src/sessionJump.ts";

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

test("worktree name search accepts Windows paths", () => {
  const windows = [{ id: "win", label: "Windows session", worktreeBinding: { root: "C:\\work\\WinTree" } }] as never;
  assert.deepEqual(jumpCandidates(windows, "wintree", []).map(s => s.id), ["win"]);
});
