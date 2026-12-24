import assert from "node:assert/strict";
import test from "node:test";
import { PromptReadiness, dismissForData, nextPrompt, validDraft, PromptDismissals } from "../src/nextPrompt.ts";
import type { SessionInfo } from "../src/api.ts";

const suggestion = {
  prompt: "Rerun the delayed refresh test.", kind: "verify" as const, reason: "Refresh changed.",
  confidence: 0.9, turn: "launch:3", revision: "42", observedAt: "2026-12-22T10:01:00Z",
};
const session = {
  id: "a", lifecycle: "alive", memoryState: "live", connectivity: "online",
  attention: "idle", observedStatus: "done", attentionOrigin: "harness_hook",
  attentionSource: "agent", attentionUpdatedAt: suggestion.observedAt, promptSuggestion: suggestion,
} as SessionInfo;

test("only a current native completion can offer a follow-up", () => {
  assert.equal(nextPrompt(session)?.prompt, suggestion.prompt);
  for (const change of [
    { attention: "working" }, { attention: "needs_you" }, { attentionReason: "approval" },
    { attentionOrigin: "peon" }, { observedStatus: "stale" }, { connectivity: "offline" },
    { lifecycle: "dead" }, { atUsageLimit: true }, { needsUserInput: true },
    { attentionUpdatedAt: "later" }, { promptSuggestion: undefined, nextAction: "stale" },
  ]) assert.equal(nextPrompt({ ...session, ...change } as SessionInfo), null);
});

test("invalid output and unsafe edits are rejected", () => {
  for (const prompt of [" ", "one\ntwo", "a\u001bb", "a\u2028b", "\u202eabc", "x".repeat(241)]) {
    assert.equal(validDraft(prompt), false);
  }
  assert.ok(validDraft("😀".repeat(240)));
  for (const confidence of [NaN, 0.79, 1.1]) {
    assert.equal(nextPrompt({ ...session, promptSuggestion: { ...suggestion, confidence } }), null);
  }
});

test("dismissals survive refocus but stay scoped to workspace, session and turn", () => {
  const dismissed = new PromptDismissals();
  dismissed.hide("w", "a", suggestion.turn);
  dismissed.hide("w", "a", "launch:5");
  assert.ok(dismissed.has("w", "a", suggestion.turn));
  assert.ok(!dismissed.has("other", "a", suggestion.turn));
  assert.ok(!dismissed.has("w", "b", suggestion.turn));
  assert.ok(!dismissed.has("w", "a", "launch:4"));
});

test("terminal focus reports preserve suggestions, actual input dismisses them", () => {
  assert.equal(dismissForData("\x1b[I"), false);
  assert.equal(dismissForData("\x1b[O"), false);
  assert.equal(dismissForData("x"), true);
  assert.equal(dismissForData("\x1b[Itext"), true);
  assert.equal(dismissForData("\r"), true);
});

test("replay, disconnect and input before the first suggestion block delivery", () => {
  const gate = new PromptReadiness();
  const now = Date.parse(suggestion.observedAt);
  assert.equal(gate.allows(suggestion.observedAt), false);
  gate.setLive(true);
  gate.input("\x1b[O", now);
  gate.input("\x1b[I", now);
  assert.ok(gate.allows(suggestion.observedAt));
  gate.input("p", now);
  assert.equal(gate.allows(suggestion.observedAt), false);
  assert.equal(gate.allows(new Date(now - 1).toISOString()), false);
  assert.equal(gate.allows("bad"), false);
  assert.ok(gate.allows(new Date(now + 100).toISOString()));
  gate.setLive(false);
  assert.equal(gate.allows(new Date(now + 100).toISOString()), false);
});
