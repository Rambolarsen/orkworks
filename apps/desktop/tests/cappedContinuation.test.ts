import test from "node:test";
import assert from "node:assert/strict";
import { claudeStartTarget, cappedContinuation, type CapacitySession } from "../src/cappedContinuation.ts";

const codex = { id: "codex", name: "Codex", retired: false };
const claude = { id: "claude-code", name: "Claude Code", retired: false };
const other = { id: "other", name: "Other", retired: false };
const source: CapacitySession = {
  id: "source", lifecycle: "alive", harnessId: "codex", atUsageLimit: true,
  usageLimitLatchedAt: "2026-01-01T00:00:00Z",
};
const tools = [codex, other, claude];

test("old evidence keeps its original time and the switch is only a suggestion", () => {
  const advice = cappedContinuation("source", [source], tools, []);
  assert.equal(advice?.alternative?.id, "claude-code");
  assert.equal(advice?.detectedAt, source.usageLimitLatchedAt);
  assert.deepEqual(tools.map(t => t.id), ["codex", "other", "claude-code"]);
});

test("inherited cap uses a live peer's evidence or reports unknown age", () => {
  const peer = { ...source, id: "peer" };
  const inherited = { ...source, usageLimitInherited: true };
  assert.equal(cappedContinuation("source", [inherited], tools, [])?.detectedAt, undefined);
  assert.equal(cappedContinuation("source", [inherited, peer], tools, [])?.detectedAt, peer.usageLimitLatchedAt);
});

test("cleared, checking, missing and historical sources withdraw the offer", () => {
  for (const change of [{ atUsageLimit: false }, { capacityCheckPending: true },
    { lifecycle: "dead" as const }, { sessionState: "archived" as const }]) {
    assert.equal(cappedContinuation("source", [{ ...source, ...change }], tools, []), null);
  }
  assert.equal(cappedContinuation("source", [], tools, []), null);
});

test("live caps, runtime caps, disabled tools, Shell and retired tools cannot be suggested", () => {
  const busy = { ...source, id: "busy", harnessId: "claude-code" };
  assert.equal(cappedContinuation("source", [source, busy], tools, [])?.alternative?.id, "other");
  for (const effectiveState of ["capped", "disabled", "checking_capacity"] as const) {
    const providers = [{ id: "alias", harnessId: claude.id, effectiveState }];
    assert.equal(cappedContinuation("source", [source], tools, providers)?.alternative?.id, "other");
  }
  const unavailable = [codex, { ...other, retired: true }, { ...other, id: "generic-shell" }];
  assert.equal(cappedContinuation("source", [source], unavailable, [])?.alternative, undefined);
});

test("unresolved provider state cannot recommend a tool before the cap lookup finishes", () => {
  const pending = cappedContinuation("source", [source], tools, null);
  assert.equal(pending?.alternative, undefined);
  const resolved = cappedContinuation("source", [source], tools, [
    { id: "claude-code", effectiveState: "capped" },
  ]);
  assert.equal(resolved?.alternative?.id, "other");
});

test("direct Start requires a live capped Codex source and selectable Claude", () => {
  const target = (sessions: CapacitySession[], selected = "codex") =>
    claudeStartTarget("source", sessions, tools, [], selected);
  assert.equal(target([source]), claude);
  assert.equal(target([{ ...source, usageLimitInherited: true }]), claude);
  assert.equal(target([source], "other"), undefined);
  assert.equal(target([{ ...source, atUsageLimit: false }]), undefined);
  assert.equal(target([{ ...source, harnessId: "other" }]), undefined);
  assert.equal(target([source, { ...source, id: "peer", harnessId: "claude-code" }]), undefined);
  assert.equal(claudeStartTarget("source", [source], tools, null, "codex"), undefined);
  assert.equal(claudeStartTarget("source", [source], [codex, other], [], "codex"), undefined);
  for (const effectiveState of ["capped", "disabled", "checking_capacity"] as const) {
    const runtime = [{ id: "claude-code", effectiveState }];
    assert.equal(claudeStartTarget("source", [source], tools, runtime, "codex"), undefined);
  }
});
