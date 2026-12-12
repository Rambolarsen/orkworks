// Renderer-only contract. Capture IDs, grant authority and paths stay in main.
export type CaptureSubject = { workspaceIdentity: string; sessionId: string; createdAt: string };
export type CaptureView = { state: "armed" | "claimed" | "ready" | "unavailable"; reason: string | null };
type SaveResult = "busy" | "cancelled" | "destinationUnavailable" | "captureUnavailable" | "saved" | "unknown";
export interface CaptureBridge {
  select(subject: CaptureSubject | null): Promise<void>;
  arm(): Promise<CaptureView | null>;
  status(): Promise<CaptureView>;
  preview(): Promise<string>;
  save(): Promise<SaveResult>;
  discard(): Promise<void>;
  onInvalidated(callback: () => void): () => void;
}
export type CaptureInspectorState = {
  available: boolean;
  phase: "idle" | "confirming" | "exporting" | CaptureView["state"];
  reason: string | null;
  preview: string | null;
  previewPending: boolean;
  saveResult: SaveResult | null;
};

export const initialCaptureInspectorState: CaptureInspectorState = {
  available: false, phase: "idle", reason: null, preview: null, previewPending: false, saveResult: null,
};

const pollIntervalMs = 1000;
const statusTimeoutMs = 3000;
type Scheduler = { schedule(callback: () => void, delayMs: number): () => void };
const browserScheduler: Scheduler = {
  schedule(callback, delayMs) {
    const timer = setTimeout(callback, delayMs);
    return () => clearTimeout(timer);
  },
};

/** Exact JSON is displayed as text; literal control/format characters are visible escapes. */
export function visibleCaptureText(text: string): string {
  return text.replace(/[\p{Cc}\p{Cf}]/gu, character => {
    const code = character.codePointAt(0)!;
    return code <= 0xffff ? "\\u" + code.toString(16).padStart(4, "0") : "\\u{" + code.toString(16) + "}";
  });
}

/** One mounted selected inspector. Epoch invalidation fences every asynchronous result. */
export function createPeonCaptureInspector(
  bridge: CaptureBridge,
  subject: CaptureSubject,
  notify: (state: CaptureInspectorState) => void,
  scheduler: Scheduler = browserScheduler,
) {
  let state = { ...initialCaptureInspectorState };
  let disposed = false;
  let epoch = 0;
  let cancelPoll: (() => void) | null = null;
  let cancelTimeout: (() => void) | null = null;

  function publish(patch: Partial<CaptureInspectorState>): void {
    state = { ...state, ...patch };
    notify(state);
  }
  const current = (token: number) => !disposed && token === epoch;
  function stopPolling(): void {
    cancelPoll?.();
    cancelTimeout?.();
    cancelPoll = cancelTimeout = null;
  }
  function clear(phase: CaptureInspectorState["phase"], reason: string | null = null): number {
    epoch++;
    stopPolling();
    publish({ phase, reason, preview: null, previewPending: false, saveResult: null });
    return epoch;
  }
  function fail(token: number, reason: string | null = null): void {
    if (!current(token)) return;
    clear("unavailable", reason);
    // A failed status or ownership notification cannot leave an invisible
    // renewing slot. Main owns best-effort revoke and the lease backstop.
    void bridge.discard().catch(() => {});
  }
  function schedulePoll(token: number): void {
    if (!current(token)) return;
    cancelPoll = scheduler.schedule(() => {
      if (!current(token)) return;
      cancelPoll = null;
      void poll(token);
    }, pollIntervalMs);
  }
  async function poll(token: number): Promise<void> {
    cancelTimeout = scheduler.schedule(() => fail(token), statusTimeoutMs);
    try {
      const result = await bridge.status();
      if (!current(token)) return;
      cancelTimeout?.();
      cancelTimeout = null;
      if (result.state === "unavailable") { fail(token, result.reason); return; }
      publish({
        phase: result.state, reason: result.reason,
        ...(result.state !== "ready" ? { preview: null, previewPending: false } : {}),
      });
      schedulePoll(token);
    } catch {
      fail(token);
    }
  }

  notify(state);
  const unsubscribe = bridge.onInvalidated(() => {
    if (disposed || state.phase === "exporting") return;
    if (state.available) fail(epoch);
    else clear("unavailable");
  });
  // A successful main selection is the availability check; closed qualification
  // is deliberately silent and never starts a capture or status poll.
  void bridge.select(subject).then(() => {
    if (current(0)) publish({ available: true });
  }).catch(() => {});

  return {
    arm(): void {
      if (disposed || !state.available || (state.phase !== "idle" && state.phase !== "unavailable")) return;
      const token = clear("confirming");
      void (async () => {
        try {
          // Explicit fresh action re-registers selection if main invalidated it.
          await bridge.select(subject);
          if (!current(token)) return;
          const result = await bridge.arm();
          if (!current(token)) return;
          if (result === null) { clear("idle"); return; }
          if (result.state !== "armed") { fail(token, result.reason); return; }
          publish({ phase: result.state, reason: result.reason });
          schedulePoll(token);
        } catch { fail(token); }
      })();
    },
    preview(): void {
      if (disposed || state.phase !== "ready" || state.previewPending || state.preview !== null) return;
      const token = epoch;
      publish({ previewPending: true, saveResult: null });
      void bridge.preview().then(text => {
        if (current(token) && state.phase === "ready" && state.previewPending) {
          publish({ preview: visibleCaptureText(text), previewPending: false });
        }
      }).catch(() => fail(token));
    },
    save(): void {
      if (disposed || state.phase !== "ready" || state.preview === null) return;
      const token = clear("exporting");
      void bridge.save().then(result => {
        if (!current(token)) return;
        if (result === "busy" || result === "cancelled" || result === "destinationUnavailable") {
          publish({ phase: "ready", saveResult: result });
          schedulePoll(token);
        } else {
          publish({ phase: result === "captureUnavailable" ? "unavailable" : "idle", saveResult: result });
        }
      }).catch(() => fail(token));
    },
    discard(): void {
      if (disposed || !state.available) return;
      // A dispatched commit can still finish. Keep its content-free receipt
      // visible in this inspector while main cancels any precommit operation.
      if (state.phase !== "exporting") clear("idle");
      void bridge.discard().catch(() => {});
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      epoch++;
      stopPolling();
      state = { ...initialCaptureInspectorState };
      unsubscribe();
      // Send before the next mounted inspector selects its subject.
      void bridge.select(null).catch(() => {});
    },
  };
}
