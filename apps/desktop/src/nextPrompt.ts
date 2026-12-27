import type { Terminal } from "@xterm/xterm";
import { sessionCodingTool } from "./sessionProviderContext.ts";
import type { SessionInfo } from "./api.ts";

export interface PromptSuggestion {
  prompt: string;
  reason: string;
  confidence: number;
  kind: "continue" | "verify" | "review" | "debug" | "handover";
  turn: string;
  revision: string;
  outputCursor: number;
  observedAt: string;
  codexDone?: boolean;
}

export function validDraft(text: unknown): text is string {
  return typeof text === "string" && text.length <= 480 && text.trim().length > 0
    && [...text].length <= 240 && !/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(text);
}

// Counts selected, idle observations, including Codex idle without a confirmed
// done marker. The marker is mandatory for display, even when a draft exists.
export function promptIdleAt(session: SessionInfo): string | undefined {
  const hook = session.attentionSource === "agent" && session.attentionOrigin === "harness_hook";
  const codexIdle = sessionCodingTool(session) === "codex"
    && session.attentionSource === "backend_inference" && session.attentionOrigin === "codex_terminal"
    && session.observedStatus === "idle";
  if (session.lifecycle !== "alive" || session.memoryState !== "live"
    || session.connectivity !== "online" || session.sessionState === "archived"
    || session.sessionState === "closed" || session.startupFailure || session.terminalOutcome
    || session.attention !== "idle" || session.attentionReason || session.needsUserInput
    || session.atUsageLimit || session.capacityCheckPending
    || !(hook || codexIdle)
    || (session.observedStatus !== "done" && session.observedStatus !== "idle")
  ) return undefined;
  return session.attentionUpdatedAt ?? undefined;
}

export function nextPrompt(session: SessionInfo): PromptSuggestion | null {
  const s = session.promptSuggestion;
  if (!s || !s.observedAt || s.observedAt !== promptIdleAt(session)
    || (session.attentionOrigin === "codex_terminal" && s.codexDone !== true)
    || !validDraft(s.turn) || !validDraft(s.revision)
    || !Number.isSafeInteger(s.outputCursor) || s.outputCursor < 0
    || !Number.isFinite(s.confidence) || s.confidence < 0.8 || s.confidence > 1
    || !["continue", "verify", "review", "debug", "handover"].includes(s.kind)
    || !validDraft(s.prompt) || !validDraft(s.reason)) return null;
  return s;
}

// Keep identities only. Never retain an edited draft after leaving its session.
export class PromptDismissals {
  private readonly turns = new Set<string>();

  hide(workspace: string, session: string, turn: string) {
    const key = JSON.stringify([workspace, session, turn]);
    this.turns.delete(key);
    this.turns.add(key);
    if (this.turns.size > 512) this.turns.delete(this.turns.keys().next().value!);
  }

  has(workspace: string, session: string, turn: string) {
    return this.turns.has(JSON.stringify([workspace, session, turn]));
  }
}

// xterm emits these onData reports when a harness enables focus tracking.
export function dismissForData(data: string): boolean {
  return data !== "\x1b[I" && data !== "\x1b[O";
}

// Renderer and sidecar use the same machine clock. Reject delayed snapshots
// even when the user started typing before a suggestion component mounted.
export class PromptReadiness {
  readonly promptCounts = { idle: 0, received: 0, displayed: 0 };
  private readonly lastCounted = { idle: "", received: "", displayed: "" };

  countPrompt(stamp: string, stage: keyof typeof this.promptCounts) {
    if (this.lastCounted[stage] === stamp) return;
    this.lastCounted[stage] = stamp;
    this.promptCounts[stage]++;
    console.debug("[Next Prompt] selected terminal", { ...this.promptCounts });
  }

  private live = false;
  private lastInput = -Infinity;
  private parsedCursor = 0;
  private minimumCursor = 0;

  private replayGeneration = 0;

  // One binary socket frame per sidecar replay chunk. xterm invokes each
  // callback after parsing that frame, before parsing the following frame.
  writeFrame(terminal: Pick<Terminal, "write">, bytes: Uint8Array, notify: () => void) {
    terminal.write(bytes, () => {
      if (!this.live) return;
      this.parsedCursor++;
      notify();
    });
  }

  gap(terminal: Pick<Terminal, "write">, cursor: number, checkpoint: Uint8Array, notify: () => void) {
    this.minimumCursor = Math.max(this.minimumCursor, cursor);
    notify();
    terminal.write(checkpoint, () => {
      this.parsedCursor = cursor;
      notify();
    });
  }

  // A live status can precede the session snapshot. It can only revoke
  // a draft. Replayed history must not suppress a current suggestion.
  watchStatus(terminal: Pick<Terminal, "parser">, notify: () => void) {
    return terminal.parser.registerOscHandler(7501, payload => {
      if (this.live && /(?:^|:)state=(?:working|blocked|error|clear)(?:$|:)/.test(payload)) {
        // Reject snapshots taken before this frame, including late arrivals.
        this.minimumCursor = Math.max(this.minimumCursor, this.parsedCursor + 1);
        notify();
      }
      return false;
    });
  }

  pause() {
    this.live = false;
    this.replayGeneration++;
  }

  finishReplay(terminal: Pick<Terminal, "write">, notify: () => void, cursor = 0) {
    const generation = ++this.replayGeneration;
    // The socket marker can arrive before xterm parses the replay's cursor
    // and buffer switches. Queue a zero-byte barrier behind those writes.
    terminal.write(new Uint8Array(0), () => {
      if (generation !== this.replayGeneration) return;
      this.parsedCursor = cursor;
      this.live = true;
      notify();
    });
  }

  input(data: string, at = Date.now()) {
    if (data && dismissForData(data)) this.invalidate(at);
  }

  invalidate(at = Date.now()) {
    this.lastInput = Math.max(this.lastInput, at);
  }

  allows(observedAt: string, cursor = 0): boolean {
    return this.live && Date.parse(observedAt) > this.lastInput
      && cursor >= this.minimumCursor && cursor <= this.parsedCursor;
  }
}
