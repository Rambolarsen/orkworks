import type { BrowserWindow, IpcMain, IpcMainInvokeEvent, MessageBoxOptions } from "electron";
import type { PrivateCaptureExport } from "./privateCaptureExport.ts";
import { sidecarSend } from "./sidecarClient.ts";
import type { ReadyBackendContext, ReadyNavigationIdentity, WorkspaceRuntime } from "./workspaceRuntime.ts";

type Target = { workspaceIdentity: string; sessionId: string; createdAt: string };
type Selection = { target: Target; ready: ReadyNavigationIdentity; frame: IpcMainInvokeEvent["senderFrame"] };
type Slot = { selection: Selection; id: string; previewed: boolean };
type SaveOperation = { captured: Slot; controller: AbortController; phase: "preflight" | "consuming" | "consumed" };
export type PeonCaptureSaveResult = "busy" | "cancelled" | "destinationUnavailable" | "captureUnavailable" | "saved" | "unknown";
type View = { state: "armed" | "claimed" | "ready" | "unavailable"; reason: string | null };
export type { Target as PeonCaptureTarget, View as PeonCaptureView };
type Receipt = Omit<View, "state"> & { captureId: string; state: View["state"] | "reserved" };
type Request = { action: "reserve" } | { action: "arm" | "status" | "preview" | "consumeForExport" | "revoke"; captureId: string }
  | { action: "renew"; captureId: string; leaseSequence: number };

interface Dependencies {
  ipc: Pick<IpcMain, "handle">;
  runtime: Pick<WorkspaceRuntime, "getReadyNavigationIdentity" | "runReady">;
  getWindow(): BrowserWindow | null;
  documentUrl(): string;
  qualified(): boolean;
  debugEnabled(): boolean;
  authorityStable?(): boolean;
  confirm(window: BrowserWindow, options: MessageBoxOptions): Promise<boolean>;
  chooseSavePath(window: BrowserWindow): Promise<string | null>;
  prepareExport(path: string, signal: AbortSignal): Promise<PrivateCaptureExport>;
  notifyInvalidated?(frame: Selection["frame"]): void;
  send?: typeof sidecarSend;
  schedule?: (callback: () => Promise<void>, delayMs: number) => () => void;
}

const renewalIntervalMs = 2000;
const statusLimit = 2048;
const packetLimit = 64 * 1024;
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const reasons = new Set(["expired", "dispatchUnavailable", "sensitive", "tooLarge", "invalidProof"]);
const unavailable = () => new Error("Peon evaluation capture unavailable.");
function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}
function bounded(value: unknown, limit: number): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= limit && !/[\p{Cc}\p{Cf}]/u.test(value);
}
export function targetFrom(value: unknown): Target {
  const input = record(value);
  if (Object.keys(input).length !== 3 || !bounded(input.workspaceIdentity, 4096)
    || !bounded(input.sessionId, 256) || !bounded(input.createdAt, 80)) throw unavailable();
  return { workspaceIdentity: input.workspaceIdentity, sessionId: input.sessionId, createdAt: input.createdAt };
}

export async function boundedJsonText(response: Response, limit: number): Promise<string> {
  if (!response.ok || !response.body || response.headers.get("content-type")?.split(";")[0] !== "application/json") {
    await response.body?.cancel().catch(() => {});
    throw unavailable();
  }
  const reader = response.body.getReader();
  try {
    const bytes = new Uint8Array(limit);
    let length = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (length + value.byteLength > limit) throw unavailable();
      bytes.set(value, length);
      length += value.byteLength;
    }
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes.subarray(0, length));
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

async function readPacket(response: Response): Promise<string> {
  const text = await boundedJsonText(response, packetLimit);
  const packet: unknown = JSON.parse(text);
  if (!packet || typeof packet !== "object" || Array.isArray(packet)) throw unavailable();
  return text;
}

function receiptFrom(text: string): Receipt {
  const body = record(JSON.parse(text));
  const { captureId, state, reason } = body;
  if (typeof captureId !== "string" || !uuid.test(captureId)
    || (state !== "reserved" && state !== "armed" && state !== "claimed" && state !== "ready" && state !== "unavailable")
    || (state === "unavailable" ? typeof reason !== "string" || !reasons.has(reason) : reason !== null)) throw unavailable();
  return { captureId, state, reason: reason as string | null };
}

function confirmation(session: Record<string, unknown>, target: Target): MessageBoxOptions {
  const label = typeof session.label === "string" ? session.label.replace(/[\p{Cc}\p{Cf}]/gu, " ").slice(0, 160) : "Session";
  return {
    type: "question", title: "Capture next Peon observation", message: "Capture one ordinary Peon observation?",
    detail: `${label}\nSession: ${target.sessionId}\nCreated: ${target.createdAt}\n\nThe exact terminal rows and parsed candidates may contain sensitive text. Capture is local only and automatic screening is incomplete. A saved file would be outside OrkWorks history deletion. No additional inference will be requested.`,
    buttons: ["Cancel", "Capture next observation"], defaultId: 0, cancelId: 0, noLink: true,
  };
}

/** Main owns one selected, confirmed capture ID; renderer callers never supply it or a destination. */
export function installPeonCaptureIpc(deps: Dependencies): { invalidate(): void } {
  const send = deps.send ?? sidecarSend;
  const schedule = deps.schedule ?? ((callback: () => Promise<void>, delayMs: number) => {
    const timer = setTimeout(() => { void callback(); }, delayMs);
    timer.unref();
    return () => clearTimeout(timer);
  });
  let selected: Selection | null = null;
  let pending: Slot | null = null;
  let slot: Slot | null = null;
  let cancelRenewal: (() => void) | null = null;
  let saving: SaveOperation | null = null;
  let arming = false;
  let revoking = 0;

  function trustedFrame(frame: Selection["frame"]): BrowserWindow | null {
    try {
      const window = deps.getWindow();
      if (!deps.qualified() || !deps.debugEnabled() || deps.authorityStable?.() === false || !window || window.isDestroyed()
        || window.webContents.isDestroyed() || !frame || frame !== window.webContents.mainFrame
        || new URL(frame.url).href !== new URL(deps.documentUrl()).href) return null;
      return window;
    } catch { return null; }
  }

  function trustedWindow(event: IpcMainInvokeEvent): BrowserWindow | null {
    const window = trustedFrame(event.senderFrame);
    return window && event.sender === window.webContents ? window : null;
  }

  function currentSelection(selection: Selection): void {
    if (selected !== selection || !trustedFrame(selection.frame) || !selection.ready.isCurrent()) throw unavailable();
  }

  function current(event: IpcMainInvokeEvent, selection: Selection): void {
    if (selection.frame !== event.senderFrame || !trustedWindow(event)) throw unavailable();
    currentSelection(selection);
  }

  function run<T>(selection: Selection, operation: (context: ReadyBackendContext) => Promise<T>): Promise<T> {
    if (!selection.ready.isCurrent()) throw unavailable();
    return deps.runtime.runReady(ctx => {
      if (ctx.generation !== selection.ready.generation || ctx.workspaceIdentity !== selection.target.workspaceIdentity) throw unavailable();
      return operation(ctx);
    }, { expectedWorkspaceIdentity: selection.target.workspaceIdentity });
  }

  function request(selection: Selection, body: Request, authorize?: () => void, signal?: AbortSignal): Promise<Response> {
    return run(selection, ctx => {
      // runReady can yield before entering this callback. Recheck local
      // ownership at the actual send boundary, not only on timer entry.
      authorize?.();
      return send(ctx.port, `sessions/${encodeURIComponent(selection.target.sessionId)}/peon-evaluation-capture`, {
        method: "POST", jsonBody: body, token: ctx.token,
        signal: signal ? AbortSignal.any([ctx.signal, signal]) : ctx.signal,
        timeoutMs: body.action === "renew" ? renewalIntervalMs : 10_000,
      });
    });
  }

  async function revoke(previous: Slot): Promise<void> {
    revoking++;
    try { await request(previous.selection, { action: "revoke", captureId: previous.id }); }
    catch { /* A lost workspace/sidecar is independently revoked there. No content in errors. */ }
    finally { revoking--; }
  }

  function clearSlot(): Promise<void> {
    const previous = slot ?? pending;
    const consumed = saving?.phase === "consumed" && saving.captured === previous;
    saving?.controller.abort();
    slot = null;
    pending = null;
    cancelRenewal?.();
    cancelRenewal = null;
    return previous && !consumed ? revoke(previous) : Promise.resolve();
  }

  function consuming(captured: Slot): boolean {
    return saving?.captured === captured && saving.phase !== "preflight";
  }

  function scheduleRenewal(captured: Slot, sequence: number): void {
    cancelRenewal = schedule(async () => {
      if (slot !== captured || consuming(captured)) return;
      cancelRenewal = null;
      const authorize = () => {
        currentSelection(captured.selection);
        if (slot !== captured || consuming(captured)) throw unavailable();
      };
      try {
        authorize();
        const response = await request(captured.selection, {
          action: "renew", captureId: captured.id, leaseSequence: sequence,
        }, authorize);
        if (response.status !== 204) throw unavailable();
        authorize();
        // One request at a time; an ambiguous ACK stops the chain, never
        // retries a sequence. The sidecar owns the expiry deadline.
        scheduleRenewal(captured, sequence + 1);
      } catch {
        if (slot === captured && !consuming(captured)) {
          const cleanup = clearSlot();
          notifyInvalidated(captured.selection);
          await cleanup;
        }
      }
    }, renewalIntervalMs);
  }

  function notifyInvalidated(selection: Selection): void {
    // Content-free notification to the original frame; destruction must not
    // prevent local clearing or remote best-effort revoke.
    try { deps.notifyInvalidated?.(selection.frame); } catch { /* frame gone */ }
  }

  function invalidate(): void {
    const previous = selected;
    selected = null;
    void clearSlot();
    if (previous) notifyInvalidated(previous);
  }

  async function readLive(selection: Selection): Promise<Record<string, unknown>> {
    return run(selection, async ctx => {
      const response = await send(ctx.port, "sessions", { token: ctx.token, signal: ctx.signal, timeoutMs: 10_000 });
      if (!response.ok) throw unavailable();
      const sessions: unknown = await response.json();
      if (!Array.isArray(sessions)) throw unavailable();
      const session = record(sessions.find(entry => record(entry).id === selection.target.sessionId));
      if (session.created_at !== selection.target.createdAt || session.lifecycle !== "alive"
        || session.lifecyclePhase !== "active" || session.sessionState !== "active") throw unavailable();
      return session;
    });
  }

  async function arm(event: IpcMainInvokeEvent, window: BrowserWindow): Promise<View | null> {
    const selection = selected;
    if (!selection || slot || arming || revoking) throw unavailable();
    current(event, selection);
    arming = true;
    try {
      const session = await readLive(selection);
      current(event, selection);
      if (!await deps.confirm(window, confirmation(session, selection.target))) return null;
      current(event, selection);
      await readLive(selection);
      current(event, selection);
      const reservation = receiptFrom(await boundedJsonText(await request(selection, { action: "reserve" },
        () => current(event, selection)), statusLimit));
      const created = { selection, id: reservation.captureId, previewed: false };
      // The known ID is cancellable before the arm request is sent.
      pending = created;
      const authorize = () => {
        current(event, selection);
        if (pending !== created) throw unavailable();
      };
      try {
        authorize();
        if (reservation.state !== "reserved") throw unavailable();
        const receipt = receiptFrom(await boundedJsonText(await request(selection, {
          action: "arm", captureId: created.id,
        }, authorize), statusLimit));
        authorize();
        if (receipt.captureId !== created.id || receipt.state !== "armed") throw unavailable();
        pending = null;
        slot = created;
        scheduleRenewal(created, 1);
        return { state: receipt.state, reason: receipt.reason };
      } catch {
        // On local cancellation clearSlot already tried the known ID. A
        // failed revoke cannot restore access; the owner lease expires.
        if (pending === created || slot === created) await clearSlot();
        throw unavailable();
      }
    } finally { arming = false; }
  }

  async function selectedSlot<T>(event: IpcMainInvokeEvent, operation: (value: Slot, authorize: () => void) => Promise<T>): Promise<T> {
    const captured = slot;
    if (!captured) throw unavailable();
    const authorize = () => {
      current(event, captured.selection);
      if (slot !== captured || consuming(captured)) throw unavailable();
    };
    authorize();
    const result = await operation(captured, authorize);
    authorize();
    return result;
  }

  async function save(event: IpcMainInvokeEvent, window: BrowserWindow): Promise<PeonCaptureSaveResult> {
    const captured = slot;
    if (!captured?.previewed || saving?.captured === captured) throw unavailable();
    current(event, captured.selection);
    if (saving) return "busy";
    const operation: SaveOperation = { captured, controller: new AbortController(), phase: "preflight" };
    saving = operation;
    const signal = operation.controller.signal;
    const authorize = () => {
      current(event, captured.selection);
      if (slot !== captured || signal.aborted) throw unavailable();
    };
    let helper: PrivateCaptureExport | undefined;
    try {
      const path = await deps.chooseSavePath(window);
      authorize();
      if (path === null) return "cancelled";
      try {
        helper = await deps.prepareExport(path, signal);
      } catch {
        authorize();
        return "destinationUnavailable";
      }
      authorize();
      const packet = await readPacket(await request(captured.selection, {
        action: "consumeForExport", captureId: captured.id,
      }, () => {
        authorize();
        // Retire local reads and renewal at dispatch, even if the response is lost.
        operation.phase = "consuming";
        cancelRenewal?.();
        cancelRenewal = null;
      }, signal));
      operation.phase = "consumed";
      authorize();
      await helper.stage(packet);
      // Commit dispatch is synchronous. This check and dispatch share a turn.
      authorize();
      return await helper.commit();
    } catch {
      if (slot === captured) void clearSlot();
      return "captureUnavailable";
    } finally {
      helper?.cancel();
      if (operation.phase !== "preflight" && slot === captured) void clearSlot();
      saving = null;
    }
  }

  function handle(name: string, action: (event: IpcMainInvokeEvent, window: BrowserWindow, args: unknown[]) => unknown): void {
    deps.ipc.handle(`peon-capture:${name}`, async (event, ...args: unknown[]) => {
      try {
        const window = trustedWindow(event);
        if (!window) throw unavailable();
        return await action(event, window, args);
      } catch { throw unavailable(); } // Never propagate response bodies or native-path errors.
    });
  }
  function noArgs(args: unknown[]): void { if (args.length) throw unavailable(); }

  handle("select", async (event, _window, args) => {
    if (args.length !== 1) throw unavailable();
    if (args[0] === null) { selected = null; await clearSlot(); return; }
    const target = targetFrom(args[0]);
    const ready = deps.runtime.getReadyNavigationIdentity();
    if (target.workspaceIdentity !== ready.workspaceIdentity || !ready.isCurrent()) throw unavailable();
    if (selected?.ready.isCurrent() && selected.frame === event.senderFrame && selected.target.workspaceIdentity === target.workspaceIdentity
      && selected.target.sessionId === target.sessionId && selected.target.createdAt === target.createdAt) return;
    selected = { target, ready, frame: event.senderFrame };
    await clearSlot();
  });
  handle("arm", (event, window, args) => { noArgs(args); return arm(event, window); });
  handle("status", (event, _window, args) => {
    noArgs(args);
    return selectedSlot(event, async (captured, authorize) => {
      const view = receiptFrom(await boundedJsonText(await request(captured.selection, { action: "status", captureId: captured.id }, authorize), statusLimit));
      if (view.captureId !== captured.id || view.state === "reserved") throw unavailable();
      return { state: view.state, reason: view.reason };
    });
  });
  handle("preview", (event, _window, args) => {
    noArgs(args);
    return selectedSlot(event, async (captured, authorize) => {
      const text = await readPacket(await request(captured.selection, { action: "preview", captureId: captured.id }, authorize));
      authorize();
      captured.previewed = true;
      return text;
    });
  });
  handle("save", (event, window, args) => { noArgs(args); return save(event, window); });
  handle("discard", (event, _window, args) => {
    noArgs(args);
    if (selected) {
      current(event, selected);
      // Cancel pending confirmation/arm as well, without requiring a new selection.
      selected = { ...selected };
    }
    return clearSlot();
  });
  return { invalidate };
}
