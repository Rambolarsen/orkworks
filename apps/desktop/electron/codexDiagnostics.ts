import { randomUUID } from "node:crypto";
import type { BrowserWindow, IpcMain, IpcMainInvokeEvent, MessageBoxOptions } from "electron";
import { boundedJsonText, targetFrom, type PeonCaptureTarget } from "./peonCaptureIpc.ts";
import { sidecarSend } from "./sidecarClient.ts";
import type { ReadyNavigationIdentity, WorkspaceRuntime } from "./workspaceRuntime.ts";

type Dependencies = {
  ipc: Pick<IpcMain, "handle">;
  runtime: Pick<WorkspaceRuntime, "getReadyNavigationIdentity" | "runReady">;
  getWindow(): BrowserWindow | null;
  documentUrl(): string;
  debugEnabled(): boolean;
  confirm(window: BrowserWindow, options: MessageBoxOptions): Promise<boolean>;
  notifyCleared?(frame: IpcMainInvokeEvent["senderFrame"]): void;
  send?: typeof sidecarSend;
};
type Selection = {
  frame: IpcMainInvokeEvent["senderFrame"];
  target: PeonCaptureTarget;
  ready: ReadyNavigationIdentity;
  client: string;
  started: boolean;
};
const fields = ["hook_event_name", "model", "permission_mode", "tool_name", "tool_response"] as const;
const unavailable = () => new Error("Codex diagnostics unavailable");
function ordinal(value: unknown): string {
  if (value === null) return "absent";
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 16) throw unavailable();
  return "#" + value;
}

// Only rebuild text from known fields. The renderer never sees raw JSON,
// reporter credentials, desktop authority, run handles or correlation IDs.
function view(body: Record<string, unknown>) {
  if (body.state === "recording" && typeof body.count === "number" && Number.isInteger(body.count)
    && body.count >= 0 && body.count < 16) return { state: "recording", count: body.count };
  if (body.state === "incomplete") return { state: "incomplete" };
  if (body.state !== "preview" || !Array.isArray(body.rows) || !body.rows.length || body.rows.length > 16
    || typeof body.remainingMs !== "number" || !Number.isInteger(body.remainingMs)
    || body.remainingMs <= 0 || body.remainingMs > 600000) throw unavailable();
  const rows = body.rows.map((row, i) => {
    if (row.position !== i + 1 || !["PreToolUse", "PermissionRequest", "PostToolUse"].includes(row.kind)
      || !["Posted", "Failed", "Skipped", "Enqueued"].includes(row.delivery)
      || fields.some(key => typeof row.fields?.[key] !== "boolean")) throw unavailable();
    const present = fields.filter(key => row.fields[key]).join(", ");
    return [row.kind, row.delivery, "turn " + ordinal(row.turn), "tool use " + ordinal(row.tool_use), present]
      .filter(Boolean).join(" · ");
  });
  return { state: "preview", rows, remainingMs: body.remainingMs };
}

export function installCodexDiagnostics(deps: Dependencies) {
  let selected: Selection | null = null;
  function trusted(event: IpcMainInvokeEvent) {
    const window = deps.getWindow();
    if (!window || window.isDestroyed() || window.webContents.isDestroyed() || !deps.debugEnabled()
      || !event.senderFrame || event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame
      || new URL(event.senderFrame.url).href !== new URL(deps.documentUrl()).href) throw unavailable();
    return window;
  }
  function request(s: Selection, body: Record<string, unknown>, event?: IpcMainInvokeEvent) {
    return deps.runtime.runReady(async ctx => {
      if (!s.ready.isCurrent() || ctx.generation !== s.ready.generation || ctx.workspaceIdentity !== s.target.workspaceIdentity
        || (event && (!trusted(event) || selected !== s))) throw unavailable();
      const res = await (deps.send ?? sidecarSend)(ctx.port,
        "sessions/" + encodeURIComponent(s.target.sessionId) + "/codex-diagnostic-control", {
        token: ctx.token, method: "POST", signal: ctx.signal, timeoutMs: 1800, jsonBody: body,
        fetchImpl: (input, init) => fetch(input, { ...init, redirect: "error", cache: "no-store" }),
      });
      const result = JSON.parse(await boundedJsonText(res, 18000));
      if (event && (!trusted(event) || selected !== s || !s.ready.isCurrent())) throw unavailable();
      return result;
    }, { expectedWorkspaceIdentity: s.target.workspaceIdentity });
  }
  function clear() {
    const s = selected;
    selected = null;
    if (s?.started && s.ready.isCurrent()) {
      void request(s, { action: "dismiss", client: s.client }).catch(() => { /* short sidecar lease */ });
    }
  }
  deps.ipc.handle("codex-diagnostics", async (event, action, subject) => {
    let owned: Selection | null = null;
    try {
      const window = trusted(event);
      const target = targetFrom(subject);
      if (!/^[A-Za-z0-9_-]{1,128}$/.test(target.sessionId)) return null;
      if (action === "start") {
        if (selected) return null;
        const ready = deps.runtime.getReadyNavigationIdentity();
        if (!ready.isCurrent() || ready.workspaceIdentity !== target.workspaceIdentity) return null;
        const s: Selection = { frame: event.senderFrame, target, ready, client: randomUUID(), started: false };
        selected = owned = s;
        const { generation, format } = await request(s, { action: "check", created: target.createdAt }, event);
        if (format !== 1 || typeof generation !== "string" || !/^[a-f0-9-]{36}$/.test(generation)) throw unavailable();
        const consent = await deps.confirm(window, {
          type: "question", title: "Codex hook diagnostics", message: "Check tool and approval events for this Codex session?",
          detail: "Session " + target.sessionId + "\n\nRecords event order, field presence, delivery status and temporary turn and tool-use labels. Local memory only. No prompts, arguments, responses, save or export.\n\nStops at 15 minutes, 16 events or 16 KiB. Review within 10 minutes. Closing details, changing sessions, leaving the workspace or restarting discards the run. Missing events can make the check incomplete.",
          buttons: ["Cancel", "Start diagnostics"], defaultId: 0, cancelId: 0, noLink: true,
        });
        if (!consent || selected !== s || !ready.isCurrent()) throw unavailable();
        s.started = true;
        return view(await request(s, { action: "start", created: target.createdAt, generation, client: s.client }, event));
      }
      const s = selected;
      if (!s || s.frame !== event.senderFrame || JSON.stringify(s.target) !== JSON.stringify(target)) return null;
      owned = s;
      if (action === "dismiss") { clear(); return null; }
      if (!s.started || (action !== "status" && action !== "finish")) return null;
      return view(await request(s, { action, client: s.client }, event));
    } catch {
      if (owned && selected === owned) clear();
      return null;
    }
  });
  return () => {
    const frame = selected?.frame;
    clear();
    if (frame) {
      try { deps.notifyCleared?.(frame); } catch { /* the document was destroyed */ }
    }
  };
}
