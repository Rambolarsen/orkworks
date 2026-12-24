import type { SessionInfo } from "./api.ts";

export interface PromptSuggestion {
  prompt: string;
  reason: string;
  confidence: number;
  kind: "continue" | "verify" | "review" | "debug" | "handover";
  turn: string;
  revision: string;
  observedAt: string;
}

export function validDraft(text: unknown): text is string {
  return typeof text === "string" && text.length <= 480 && text.trim().length > 0
    && [...text].length <= 240 && !/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(text);
}

export function nextPrompt(session: SessionInfo): PromptSuggestion | null {
  const s = session.promptSuggestion;
  if (!s || session.lifecycle !== "alive" || session.memoryState !== "live"
    || session.connectivity !== "online" || session.sessionState === "archived"
    || session.sessionState === "closed" || session.startupFailure || session.terminalOutcome
    || session.attention !== "idle" || session.attentionReason || session.needsUserInput
    || session.atUsageLimit || session.capacityCheckPending
    || session.attentionSource !== "agent" || session.attentionOrigin !== "harness_hook"
    || (session.observedStatus !== "done" && session.observedStatus !== "idle")
    || !s.observedAt || s.observedAt !== session.attentionUpdatedAt
    || !validDraft(s.turn) || !validDraft(s.revision)
    || !Number.isFinite(s.confidence) || s.confidence < 0.8 || s.confidence > 1
    || !["continue", "verify", "review", "debug", "handover"].includes(s.kind)
    || !validDraft(s.prompt) || !validDraft(s.reason)) return null;
  return s;
}

// Keep identities only. Never retain an edited draft after leaving its session.
export class PromptDismissals {
  private readonly turns = new Map<string, string>();

  hide(workspace: string, session: string, turn: string) {
    const key = JSON.stringify([workspace, session]);
    this.turns.delete(key);
    this.turns.set(key, turn);
    if (this.turns.size > 512) this.turns.delete(this.turns.keys().next().value!);
  }

  has(workspace: string, session: string, turn: string) {
    return this.turns.get(JSON.stringify([workspace, session])) === turn;
  }
}
